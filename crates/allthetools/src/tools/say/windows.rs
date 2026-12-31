//! The host file of `att say` on Windows: the SpeechSynthesizer of
//! System.Speech, through PowerShell.

use anyhow::Result;

use super::plan;
use crate::host;

fn run(values: &[(&str, &str)]) -> Result<String> {
    host::powershell_with(plan::POWERSHELL, values, "Windows did not speak")
}

pub fn say(text: &str, voice: Option<&str>, wpm: Option<u32>, output: Option<&str>) -> Result<()> {
    let rate = wpm.map(|wpm| plan::sapi_rate(wpm).to_string());
    let mut values = vec![("ATT_SAY_TEXT", text)];
    values.extend(voice.map(|voice| ("ATT_SAY_VOICE", voice)));
    values.extend(rate.as_deref().map(|rate| ("ATT_SAY_RATE", rate)));
    values.extend(output.map(|output| ("ATT_SAY_OUTPUT", output)));
    run(&values)?;
    Ok(())
}

pub fn voices() -> Result<String> {
    run(&[("ATT_SAY_LIST", "1")])
}
