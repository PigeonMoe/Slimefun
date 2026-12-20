// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{PlayerRef, ServerHost, Text, TextFormError};

/// A missed title must not undo a completed research purchase or teleport.
pub(crate) fn show(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    title: Text,
    subtitle: Text,
    times: [i32; 3],
) -> Result<bool, TextFormError> {
    #[cfg(not(feature = "sdk-26-4"))]
    {
        player.title(host, &title, &subtitle, times)
    }
    #[cfg(feature = "sdk-26-4")]
    {
        // The final title displays the client's last timings and subtitle. Validate
        // both components first, then stop on the first refused or stale write.
        title.validate_depth()?;
        subtitle.validate_depth()?;
        let [fade_in, stay, fade_out] = times;
        if !player.title_times(host, fade_in, stay, fade_out) || !player.subtitle(host, subtitle)? {
            return Ok(false);
        }
        player.title(host, title)
    }
}
