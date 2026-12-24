//! The voices of macOS through `/usr/bin/say`. Only checked in CI: no Mac is available.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::{SpeechSynthesizer, TtsError, parse_say_voices, without_say_commands};
use crate::ipc::types::VoiceInfo;

const SAY: &str = "/usr/bin/say";
/// Words per minute at rate 1, about what `say` uses by itself.
const WORDS_PER_MINUTE: f32 = 175.0;

fn unavailable(err: std::io::Error) -> TtsError {
    TtsError::Unavailable(format!("cannot run {SAY}: {err}"))
}

#[derive(Debug)]
pub struct Say;

impl SpeechSynthesizer for Say {
    fn voices(&self) -> Result<Vec<VoiceInfo>, TtsError> {
        let output = Command::new(SAY)
            .args(["-v", "?"])
            .output()
            .map_err(unavailable)?;
        Ok(parse_say_voices(&String::from_utf8_lossy(&output.stdout)))
    }

    fn synthesize(
        &mut self,
        text: &str,
        voice: &str,
        rate: f32,
        out: &Path,
        cancel: &AtomicBool,
    ) -> Result<(), TtsError> {
        let mut child = Command::new(SAY)
            .args(["-v", voice])
            .args(["-r", &format!("{:.0}", WORDS_PER_MINUTE * rate)])
            .args(["--file-format=WAVE", "--data-format=LEI16@22050"])
            .arg("-o")
            .arg(out)
            .args(["-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(unavailable)?;
        let text = without_say_commands(text);
        // Closed at the end of the statement: that is the end of the text.
        let written = child
            .stdin
            .take()
            .map_or(Ok(()), |mut stdin| stdin.write_all(text.as_bytes()));
        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                // Already gone is fine; waiting reaps it either way.
                let _ = child.kill();
                let _ = child.wait();
                return Err(TtsError::Cancelled);
            }
            match child.try_wait()? {
                Some(status) => break status,
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        if !status.success() {
            let mut message = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = stderr.read_to_string(&mut message);
            }
            let message = message.trim();
            return Err(TtsError::Failed(format!(
                "say failed ({status}): {message}"
            )));
        }
        written?;
        Ok(())
    }
}
