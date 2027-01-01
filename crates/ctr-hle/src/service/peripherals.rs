//! Peripheral services the console does not have hardware for here: the
//! microphone (`mic:u`), the infrared transceiver (`ir:u`) and the cameras
//! (`cam:u`). Settings read back as they were set; events never announce
//! input because no input arrives. Command headers follow 3dbrew's MIC, IR
//! and Camera Services pages.

use crate::horizon::Horizon;
use crate::ipc::{Reply, Request};
use crate::kernel::{Handle, ObjId, Object, Reset};
use crate::result;
use crate::service::Service;

fn event(h: &mut Horizon, slot: &mut Option<(Handle, ObjId)>) -> Handle {
    let (handle, _) = *slot.get_or_insert_with(|| {
        let handle = h.kernel.create_handle(Object::Event {
            signalled: false,
            reset: Reset::OneShot,
        });
        let id = h.kernel.resolve(handle).unwrap_or_default();
        (handle, id)
    });
    handle
}

/// `mic:u`, the microphone (3dbrew, "MIC Services").
#[derive(Default)]
pub struct Mic {
    sampling: bool,
    gain: u32,
    power: u32,
    clamp: u32,
    event: Option<(Handle, ObjId)>,
}

impl Service for Mic {
    fn name(&self) -> &str {
        "mic:u"
    }

    fn call(&mut self, h: &mut Horizon, _object: u32, request: &Request) -> Reply {
        let command = request.command();
        let ok = || Reply::new(command, result::SUCCESS);
        match command {
            // MapSharedMem(size, handle), UnmapSharedMem.
            0x1 | 0x2 => ok(),
            // StartSampling, AdjustSampling, StopSampling.
            0x3 => {
                self.sampling = true;
                ok()
            }
            0x4 => ok(),
            0x5 => {
                self.sampling = false;
                ok()
            }
            // IsSampling.
            0x6 => ok().word(self.sampling as u32),
            // GetEventHandle.
            0x7 => {
                let handle = event(h, &mut self.event);
                ok().handles(&[handle], false)
            }
            // SetGain, GetGain.
            0x8 => {
                self.gain = request.word(1);
                ok()
            }
            0x9 => ok().word(self.gain),
            // SetPower, GetPower.
            0xA => {
                self.power = request.word(1);
                ok()
            }
            0xB => ok().word(self.power),
            // SetIirFilterMic.
            0xC => ok(),
            // SetClamp, GetClamp.
            0xD => {
                self.clamp = request.word(1);
                ok()
            }
            0xE => ok().word(self.clamp),
            // SetAllowShellClosed and the module state flag.
            0xF | 0x10 => ok(),
            _ => h.unhandled("mic:u", request),
        }
    }
}

/// `ir:u`, the infrared transceiver: nothing is transmitted or received.
#[derive(Default)]
pub struct Ir {
    bit_rate: u32,
    event: Option<(Handle, ObjId)>,
}

impl Service for Ir {
    fn name(&self) -> &str {
        "ir:u"
    }

    fn call(&mut self, h: &mut Horizon, _object: u32, request: &Request) -> Reply {
        let command = request.command();
        let ok = || Reply::new(command, result::SUCCESS);
        match command {
            // Initialize, Shutdown.
            0x1 | 0x2 => ok(),
            // StartSendTransfer.
            0x3 => ok(),
            // WaitSendTransfer: nothing was sent.
            0x4 => ok().word(0),
            // StartRecvTransfer.
            0x5 => ok(),
            // WaitRecvTransfer: no peer answered.
            0x6 => ok().word(0),
            // GetRecvTransferCount.
            0x7 => ok().word(0),
            // GetSendState.
            0x8 => ok().word(0),
            // SetBitRate.
            0x9 => {
                self.bit_rate = request.word(1);
                ok()
            }
            // GetBitRate (some titles ask after setting).
            0xA => ok().word(self.bit_rate),
            // GetConnectionStatusEvent: never signals.
            0xB => {
                let handle = event(h, &mut self.event);
                ok().handles(&[handle], false)
            }
            _ => h.unhandled("ir:u", request),
        }
    }
}

/// `cam:u`, the two cameras: no image is captured.
#[derive(Default)]
pub struct Cam {
    lines: u32,
    bytes: u32,
    trimming: bool,
    trim_params: [u32; 4],
    exposure: u32,
    vsync: Option<(Handle, ObjId)>,
    buffer_error: Option<(Handle, ObjId)>,
}

impl Service for Cam {
    fn name(&self) -> &str {
        "cam:u"
    }

    fn call(&mut self, h: &mut Horizon, _object: u32, request: &Request) -> Reply {
        let command = request.command();
        let ok = || Reply::new(command, result::SUCCESS);
        match command {
            // StartCapture, StopCapture.
            0x1 | 0x2 => ok(),
            // IsBusy: never busy.
            0x3 => ok().word(0),
            // ClearBuffer.
            0x4 => ok(),
            // GetVsyncInterruptEvent, GetBufferErrorInterruptEvent.
            0x5 => {
                let handle = event(h, &mut self.vsync);
                ok().handles(&[handle], false)
            }
            0x6 => {
                let handle = event(h, &mut self.buffer_error);
                ok().handles(&[handle], false)
            }
            // SetReceiving.
            0x7 => ok(),
            // IsFinishedReceiving: no transfer is ever pending.
            0x8 => ok().word(1),
            // SetTransferLines, GetMaxLines.
            0x9 => {
                self.lines = request.word(1);
                ok()
            }
            0xA => ok().word(240),
            // SetTransferBytes, GetTransferBytes, GetMaxBytes.
            0xB => {
                self.bytes = request.word(1);
                ok()
            }
            0xC => ok().word(self.bytes),
            0xD => ok().word(0x10_0000),
            // SetTrimming, IsTrimming.
            0xE => {
                self.trimming = request.word(1) != 0;
                ok()
            }
            0xF => ok().word(self.trimming as u32),
            // SetTrimmingParams, GetTrimmingParams, SetTrimmingParamsCenter.
            0x10 => {
                for (i, slot) in self.trim_params.iter_mut().enumerate() {
                    *slot = request.word(1 + i);
                }
                ok()
            }
            0x11 => {
                let params = self.trim_params;
                let mut reply = ok();
                for p in params {
                    reply = reply.word(p);
                }
                reply
            }
            0x12 => {
                // Centre parameters: left/top derived from the given size.
                let width = request.word(1);
                let height = request.word(2);
                self.trim_params = [width.saturating_sub(0) / 2, height / 2, width, height];
                ok()
            }
            // Activate, SwitchContext, SetExposure and white balance.
            0x13 | 0x14 | 0x16 | 0x17 => ok(),
            0x15 => {
                self.exposure = request.word(1);
                ok()
            }
            _ => h.unhandled("cam:u", request),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::service::testing;

    #[test]
    fn mic_keeps_its_settings_and_reports_sampling() {
        let mut h = testing::console();
        let session = testing::connect(&mut h, "mic:u");
        let reply = testing::send(&mut h, session, &[0x0009_0000]);
        assert_eq!(reply[1], 0);
        assert_eq!(reply[2], 0);
        let reply = testing::send(&mut h, session, &[0x0008_0040, 0x1234]);
        assert_eq!(reply[1], 0);
        let reply = testing::send(&mut h, session, &[0x0009_0000]);
        assert_eq!(reply[2], 0x1234);
        let reply = testing::send(&mut h, session, &[0x0003_0140, 0x4000, 0, 0]);
        assert_eq!(reply[1], 0);
        let reply = testing::send(&mut h, session, &[0x0006_0000]);
        assert_eq!(reply[2], 1);
        let reply = testing::send(&mut h, session, &[0x0005_0000]);
        assert_eq!(reply[1], 0);
        let reply = testing::send(&mut h, session, &[0x0006_0000]);
        assert_eq!(reply[2], 0);
        let reply = testing::send(&mut h, session, &[0x0007_0000]);
        assert_eq!(reply[1], 0);
        assert_ne!(reply[3], 0, "event handle is never zero");
    }

    #[test]
    fn ir_and_cam_answer_without_hardware() {
        let mut h = testing::console();
        let session = testing::connect(&mut h, "ir:u");
        assert_eq!(testing::send(&mut h, session, &[0x0001_0000])[1], 0);
        assert_eq!(testing::send(&mut h, session, &[0x0009_0040, 0x1234])[1], 0);
        assert_eq!(testing::send(&mut h, session, &[0x000A_0000])[2], 0x1234);
        assert_eq!(testing::send(&mut h, session, &[0x0008_0000])[2], 0);

        let session = testing::connect(&mut h, "cam:u");
        assert_eq!(testing::send(&mut h, session, &[0x0003_0040])[2], 0);
        assert_eq!(testing::send(&mut h, session, &[0x000A_0080])[2], 240);
        assert_eq!(testing::send(&mut h, session, &[0x000B_0100, 0x4000])[1], 0);
        let reply = testing::send(&mut h, session, &[0x000C_0040]);
        assert_eq!(reply[2], 0x4000);
        let reply = testing::send(&mut h, session, &[0x0005_0040]);
        assert_eq!(reply[1], 0);
        assert_ne!(reply[3], 0);
        let reply = testing::send(&mut h, session, &[0x0010_0140, 10, 20, 30, 40]);
        assert_eq!(reply[1], 0);
        let reply = testing::send(&mut h, session, &[0x0011_0040]);
        assert_eq!(&reply[2..6], &[10, 20, 30, 40]);
    }
}
