// SPDX-License-Identifier: GPL-3.0-or-later
//! Media volume and audio focus belong to the Activity, independently of the native AAudio stream.
use std::sync::Mutex;

use jni::objects::{GlobalRef, JObject, JValue};
use winit::platform::android::activity::AndroidApp;

static FOCUS: Mutex<Option<GlobalRef>> = Mutex::new(None);

pub fn resume(android: &AndroidApp) {
    schedule(android, true);
}

pub fn suspend(android: &AndroidApp) {
    schedule(android, false);
}

fn schedule(android: &AndroidApp, active: bool) {
    let app = android.clone();
    android.run_on_java_main_thread(Box::new(move || {
        if let Err(e) = configure(&app, active) {
            log::warn!("Android media audio setup: {e}");
        }
    }));
}

fn configure(android: &AndroidApp, active: bool) -> jni::errors::Result<()> {
    // SAFETY: AndroidApp keeps its VM and global Activity reference alive for this callback.
    let vm = unsafe { jni::JavaVM::from_raw(android.vm_as_ptr().cast()) }?;
    let mut env = vm.attach_current_thread()?;
    let result = env.with_local_frame(32, |env| {
        let borrowed = unsafe { JObject::from_raw(android.activity_as_ptr().cast()) };
        let activity = env.new_local_ref(&borrowed)?;
        let service = JObject::from(env.new_string("audio")?);
        let manager = env
            .call_method(
                &activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&service)],
            )?
            .l()?;
        if manager.is_null() {
            return Ok(());
        }
        let mut focus = FOCUS.lock().unwrap_or_else(|e| e.into_inner());
        if !active {
            if let Some(request) = focus.take() {
                env.call_method(
                    &manager,
                    "abandonAudioFocusRequest",
                    "(Landroid/media/AudioFocusRequest;)I",
                    &[JValue::Object(request.as_obj())],
                )?;
            }
            return Ok(());
        }
        // Hardware volume buttons must change media volume, including when playback is stopped.
        env.call_method(&activity, "setVolumeControlStream", "(I)V", &[JValue::Int(3)])?;
        if focus.is_none() {
            let attributes = env.new_object("android/media/AudioAttributes$Builder", "()V", &[])?;
            env.call_method(&attributes, "setUsage", "(I)Landroid/media/AudioAttributes$Builder;", &[JValue::Int(1)])?;
            env.call_method(
                &attributes,
                "setContentType",
                "(I)Landroid/media/AudioAttributes$Builder;",
                &[JValue::Int(2)],
            )?;
            let attributes = env.call_method(&attributes, "build", "()Landroid/media/AudioAttributes;", &[])?.l()?;
            let builder = env.new_object("android/media/AudioFocusRequest$Builder", "(I)V", &[JValue::Int(1)])?;
            env.call_method(
                &builder,
                "setAudioAttributes",
                "(Landroid/media/AudioAttributes;)Landroid/media/AudioFocusRequest$Builder;",
                &[JValue::Object(&attributes)],
            )?;
            let request = env.call_method(&builder, "build", "()Landroid/media/AudioFocusRequest;", &[])?.l()?;
            *focus = Some(env.new_global_ref(&request)?);
        }
        if let Some(request) = &*focus {
            let granted = env
                .call_method(
                    &manager,
                    "requestAudioFocus",
                    "(Landroid/media/AudioFocusRequest;)I",
                    &[JValue::Object(request.as_obj())],
                )?
                .i()?;
            log::info!("Android media audio focus: {}", if granted == 1 { "granted" } else { "not granted" });
        }
        Ok(())
    });
    // Leave Android's Java UI thread without a pending exception if a manufacturer's service rejects a call.
    if result.is_err() && env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    result
}
