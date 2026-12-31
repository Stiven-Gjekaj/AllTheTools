//! The host file of `att notify` on Windows: a toast, through the
//! notification API of Windows Runtime in PowerShell.

use anyhow::Result;

use super::parse;
use crate::host;

pub fn show(title: &str, message: &str) -> Result<()> {
    host::powershell_with(
        parse::POWERSHELL,
        &[("ATT_NOTIFY_TITLE", title), ("ATT_NOTIFY_MESSAGE", message)],
        "Windows showed no notification",
    )?;
    Ok(())
}
