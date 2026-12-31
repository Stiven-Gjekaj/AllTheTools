//! The host file of `att notify` on macOS: `display notification` of
//! AppleScript, through `osascript`.

use anyhow::Result;

use super::parse;
use crate::host;

pub fn show(title: &str, message: &str) -> Result<()> {
    host::output("osascript", &parse::osascript_args(title, message), None)?;
    Ok(())
}
