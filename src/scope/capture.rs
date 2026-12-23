//! Event-driven shared capture of the selected Windows default endpoint.
use std::time::{Duration, Instant};

use super::{Source, frame::Analysis};
use crate::wasapi::{Format, Sample};
use anyhow::{Result, ensure};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_FAILED};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, EDataFlow, ERole, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture,
    eConsole, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl Source {
    // Keep the original multimedia output. For input, match Input EQ → Auto.
    fn endpoint(self) -> (EDataFlow, ERole, u32) {
        match self {
            Self::Output => (
                eRender,
                eMultimedia,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_LOOPBACK,
            ),
            Self::Input => (eCapture, eConsole, AUDCLNT_STREAMFLAGS_EVENTCALLBACK),
        }
    }
}

pub(super) struct Capture {
    source: Source,
    en: IMMDeviceEnumerator,
    endpoint: String,
    capture: IAudioCaptureClient,
    client: IAudioClient,
    ready: Event,
    format: Format,
    samples: Vec<f32>,
    last_packet: Instant,
    last_check: Instant,
    pub analysis: Analysis,
}

impl Capture {
    pub fn open(source: Source) -> Result<Self> {
        unsafe {
            let (flow, role, flags) = source.endpoint();
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = en.GetDefaultAudioEndpoint(flow, role)?;
            let endpoint = crate::sys::device_id(&dev)?;
            let ready = Event(CreateEventW(None, false, false, None)?);
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
            let fmt = client.GetMixFormat()?;
            let format = Format::read(fmt);
            let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 400_000, 0, fmt, None);
            CoTaskMemFree(Some(fmt as _));
            init?;
            ensure!(
                (1..=64).contains(&format.channels) && (8000..=768000).contains(&format.rate) && format.sample != Sample::Unknown,
                "Unsupported audio format"
            );
            client.SetEventHandle(ready.0)?;
            let capture: IAudioCaptureClient = client.GetService()?;
            let analysis = Analysis::new(format.rate, format.channels);
            client.Start()?;
            Ok(Self {
                source,
                en,
                endpoint,
                capture,
                client,
                ready,
                format,
                samples: Vec::new(),
                last_packet: Instant::now(),
                last_check: Instant::now(),
                analysis,
            })
        }
    }

    /// Wake on a new audio period. The timeout keeps the control channel alive
    /// if Windows stops providing samples, e.g. when a player pauses.
    pub fn read(&mut self) -> Result<bool> {
        unsafe {
            if self.last_check.elapsed() >= Duration::from_secs(1) {
                self.last_check = Instant::now();
                let (flow, role, _) = self.source.endpoint();
                let dev = self.en.GetDefaultAudioEndpoint(flow, role)?;
                ensure!(crate::sys::device_id(&dev)? == self.endpoint, "Audio device changed");
            }
            ensure!(WaitForSingleObject(self.ready.0, 45) != WAIT_FAILED, "Capture wait failed");
            let mut fresh = false;
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                self.samples.clear();
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    self.samples.resize(frames as usize * self.format.channels, 0.0);
                } else {
                    self.format.floats(data, frames as usize, &mut self.samples);
                }
                self.capture.ReleaseBuffer(frames)?;
                if flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
                    self.analysis.clear();
                }
                self.analysis.push(&self.samples);
                fresh = true;
            }
            if fresh {
                self.last_packet = Instant::now();
            } else if self.last_packet.elapsed() > Duration::from_millis(150) {
                self.analysis.clear();
            }
            Ok(fresh)
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

#[test]
fn loopback_is_only_for_playback() {
    let (flow, role, flags) = Source::Output.endpoint();
    assert_eq!((flow, role), (eRender, eMultimedia));
    assert_eq!(flags, AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_LOOPBACK);
    let (flow, role, flags) = Source::Input.endpoint();
    assert_eq!((flow, role), (eCapture, eConsole));
    assert_eq!(flags, AUDCLNT_STREAMFLAGS_EVENTCALLBACK);
}
