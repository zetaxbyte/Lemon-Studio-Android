// SPDX-License-Identifier: GPL-3.0-or-later
//! Android's window APIs control immersive mode; winit's fullscreen setter is unsupported on Android.

use jni::objects::{JObject, JValue};
use winit::platform::android::activity::AndroidApp;

/// Schedule window changes on Android's UI thread without blocking the native event loop.
pub fn apply(android: &AndroidApp) {
    let app = android.clone();
    android.run_on_java_main_thread(Box::new(move || {
        if let Err(error) = configure(&app) {
            log::warn!("Could not apply immersive fullscreen: {error}");
        }
    }));
}

fn configure(android: &AndroidApp) -> jni::errors::Result<()> {
    // SAFETY: AndroidApp owns the VM and keeps its Activity reference alive throughout this callback.
    let vm = unsafe { jni::JavaVM::from_raw(android.vm_as_ptr().cast()) }?;
    let mut env = vm.attach_current_thread()?;
    env.with_local_frame(16, |env| {
        // Borrow AndroidApp's global reference; only the new local reference is released by this frame.
        let borrowed_activity = unsafe { JObject::from_raw(android.activity_as_ptr().cast()) };
        let activity = env.new_local_ref(&borrowed_activity)?;
        let window = env.call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])?.l()?;
        let decor = env.call_method(&window, "getDecorView", "()Landroid/view/View;", &[])?.l()?;
        let sdk = AndroidApp::sdk_version();

        const FLAG_FULLSCREEN: i32 = 0x00000400;
        env.call_method(&window, "addFlags", "(I)V", &[JValue::Int(FLAG_FULLSCREEN)])?;

        let attributes =
            env.call_method(&window, "getAttributes", "()Landroid/view/WindowManager$LayoutParams;", &[])?.l()?;
        // Hint a 60 Hz display mode so 90/120 Hz devices can match the renderer's cadence when supported.
        env.set_field(&attributes, "preferredRefreshRate", "F", JValue::Float(60.0))?;
        if sdk >= 28 {
            // ALWAYS (API 30+) allows every cutout edge; SHORT_EDGES covers the landscape notch on API 28/29.
            let cutout_mode = if sdk >= 30 { 3 } else { 1 };
            env.set_field(&attributes, "layoutInDisplayCutoutMode", "I", JValue::Int(cutout_mode))?;
        }
        env.call_method(
            &window,
            "setAttributes",
            "(Landroid/view/WindowManager$LayoutParams;)V",
            &[JValue::Object(&attributes)],
        )?;

        if sdk >= 30 {
            env.call_method(&window, "setDecorFitsSystemWindows", "(Z)V", &[JValue::Bool(0)])?;
            let controller =
                env.call_method(&window, "getInsetsController", "()Landroid/view/WindowInsetsController;", &[])?.l()?;
            if !controller.is_null() {
                const SHOW_TRANSIENT_BARS_BY_SWIPE: i32 = 2;
                env.call_method(
                    &controller,
                    "setSystemBarsBehavior",
                    "(I)V",
                    &[JValue::Int(SHOW_TRANSIENT_BARS_BY_SWIPE)],
                )?;
                let system_bars =
                    env.call_static_method("android/view/WindowInsets$Type", "systemBars", "()I", &[])?.i()?;
                env.call_method(&controller, "hide", "(I)V", &[JValue::Int(system_bars)])?;
                return Ok(());
            }
        }

        // API 26–29, and a fallback while a newer window's insets controller is not attached yet.
        const LAYOUT_STABLE: i32 = 0x0100;
        const LAYOUT_HIDE_NAVIGATION: i32 = 0x0200;
        const LAYOUT_FULLSCREEN: i32 = 0x0400;
        const HIDE_NAVIGATION: i32 = 0x0002;
        const FULLSCREEN: i32 = 0x0004;
        const IMMERSIVE_STICKY: i32 = 0x1000;
        let flags = LAYOUT_STABLE
            | LAYOUT_HIDE_NAVIGATION
            | LAYOUT_FULLSCREEN
            | HIDE_NAVIGATION
            | FULLSCREEN
            | IMMERSIVE_STICKY;
        env.call_method(&decor, "setSystemUiVisibility", "(I)V", &[JValue::Int(flags)])?;
        Ok(())
    })
}
