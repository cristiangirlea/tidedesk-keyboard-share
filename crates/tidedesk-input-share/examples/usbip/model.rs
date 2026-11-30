use tidedesk_input_share::hid::REPORT_DESCRIPTOR;
use vusb::{
    descriptor::{self, DeviceDescriptor},
    model::{Descriptors, DeviceModel, Reply, Setup, Speed, Violations},
    shells::hid::{HidInterface, HidReports},
};
// Only the input endpoint delivers queued reports. Control reads always return neutral state.
struct NeutralReports;
impl HidReports for NeutralReports {
    fn get_report(&mut self, kind: u8, id: u8, _: usize, _: &mut Violations) -> Reply {
        let size = match (kind, id) {
            (1, 1) => 9,
            (1, 2) => 8,
            _ => return Reply::Stall,
        };
        let mut report = vec![0; size];
        report[0] = id;
        Reply::Data(report)
    }
    fn set_report(&mut self, _: u8, _: u8, _: &[u8], _: &mut Violations) -> Reply {
        Reply::Stall
    }
}
pub struct Fixture {
    reports: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
    descriptors: Descriptors,
    hid: HidInterface,
    pulse: Option<(std::time::Instant, u8)>,
}
impl Fixture {
    pub fn new(reports: Option<std::sync::mpsc::Receiver<Vec<u8>>>, pulse: bool) -> Self {
        let hid = HidInterface::new(0, REPORT_DESCRIPTOR.to_vec());
        let mut body = descriptor::interface(0, 0, 1, [3, 0, 0], 0).to_vec();
        body.extend(hid.descriptor());
        body.extend(descriptor::endpoint(0x81, 3, 16, 1));
        let desc = DeviceDescriptor {
            usb: 0x0200,
            class: [0; 3],
            max_packet0: 64,
            vendor: 0xffff,
            product: 0x4b54,
            device: 0x0100,
            strings: [1, 2, 3],
            configurations: 1,
        };
        Self {
            reports,
            descriptors: Descriptors {
                speed: Speed::Full,
                device: desc.bytes(),
                configs: vec![descriptor::configuration(1, 0, 0x80, 50, &body)],
                strings: vec![
                    "TideDesk".into(),
                    "TideDesk Keyboard and Mouse".into(),
                    "TKS-USBIP-QA".into(),
                ],
            },
            hid,
            pulse: pulse.then(|| (std::time::Instant::now(), 0)),
        }
    }
}
impl DeviceModel for Fixture {
    fn name(&self) -> &'static str {
        "tidedesk-hid"
    }
    fn descriptors(&self) -> &Descriptors {
        &self.descriptors
    }
    fn control(&mut self, setup: Setup, data: &[u8], v: &mut Violations) -> Reply {
        self.hid
            .control(&mut NeutralReports, setup, data, v)
            .unwrap_or(Reply::Stall)
    }
    fn out(&mut self, _: u8, _: &[u8], _: &mut Violations) -> Reply {
        Reply::Stall
    }
    fn in_transfer(&mut self, ep: u8, max: usize, _: &mut Violations) -> Reply {
        if let Some(queue) = &self.reports {
            if ep & 0x7f != 1 {
                return Reply::Stall;
            }
            return match queue.try_recv() {
                Ok(report) if report.len() <= max => Reply::Data(report),
                Ok(_) => Reply::Stall,
                Err(_) => Reply::Nak,
            };
        }
        let Some((start, phase)) = self.pulse.as_mut() else {
            return Reply::Nak;
        };
        if ep & 0x7f != 1 || max < 9 {
            return Reply::Nak;
        }
        let elapsed = start.elapsed().as_millis();
        let report = match *phase {
            0 if elapsed >= 4000 => vec![1, 0, 0, 0x73, 0, 0, 0, 0, 0], // F24 down
            1 if elapsed >= 4300 => vec![1, 0, 0, 0, 0, 0, 0, 0, 0],
            2 if elapsed >= 4600 => vec![2, 0, 11, 0, 0, 0, 0, 0],
            _ => return Reply::Nak,
        };
        *phase += 1;
        Reply::Data(report)
    }
    fn reset(&mut self) {
        self.hid.reset();
    }
}
