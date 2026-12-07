// SPDX-License-Identifier: GPL-3.0-or-later
//! Merge positional control moves between frames, retaining every event for drawing and note audition.

use os_app::app::Drag;

pub fn coalesce(drag: Option<&Drag>) -> bool {
    // These drags calculate a value from their origin/current position. Intermediate values are not strokes.
    // Everything else (painting, erasing, piano keys, recording automation, ...) is delivered unchanged.
    matches!(
        drag,
        Some(
            Drag::Window { .. }
                | Drag::WinResize { .. }
                | Drag::RackResize { .. }
                | Drag::Scroll { .. }
                | Drag::BarZoom { .. }
                | Drag::BarEdge { .. }
                | Drag::BarRows { .. }
                | Drag::PianoRowZoom { .. }
                | Drag::PianoSplit { .. }
                | Drag::BrowserSplit { .. }
                | Drag::Dialog { .. }
                | Drag::DialogBar { .. }
        )
    )
}
