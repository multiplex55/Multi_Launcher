//! Checked master-level operations for the default multimedia playback device.
//! These calls are synchronous. Resolve and use COM interfaces on a worker.
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, PartialEq, Eq)]
struct EndpointId(Arc<[u16]>);

impl fmt::Debug for EndpointId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EndpointId(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MasterSnapshot {
    endpoint: EndpointId,
    percent: u8,
}

impl MasterSnapshot {
    pub fn same_endpoint(&self, other: &Self) -> bool { self.endpoint == other.endpoint }

    pub fn percent(&self) -> u8 {
        self.percent
    }

    /// Bind a single explicit Set to the endpoint that supplied this draft.
    pub fn relative_request(&self, percent: u8) -> Result<MasterRequest, VolumeError> {
        let mut request = self.request(percent)?;
        request.expected_percent = Some(self.percent);
        Ok(request)
    }

    pub fn request(&self, percent: u8) -> Result<MasterRequest, VolumeError> {
        if percent > 100 {
            return Err(VolumeError::InvalidPercent);
        }
        Ok(MasterRequest {
            endpoint: self.endpoint.clone(),
            percent,
            expected_percent: None,
            claimed: Arc::new(AtomicBool::new(false)),
        })
    }
}

#[derive(Clone, Debug)]
pub struct MasterRequest {
    endpoint: EndpointId,
    percent: u8,
    expected_percent: Option<u8>,
    claimed: Arc<AtomicBool>,
}

impl MasterRequest {
    pub fn percent(&self) -> u8 {
        self.percent
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MasterAck {
    pub requested: u8,
    pub observed: MasterSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VolumeError {
    Unsupported,
    InvalidPercent,
    Unavailable(String),
    EndpointChanged,
    LevelChanged,
    Cancelled,
    AlreadyClaimed,
    WriteFailed(String),
    ReadbackUnknown(String),
}

impl fmt::Display for VolumeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("Master volume is only available on Windows."),
            Self::InvalidPercent => f.write_str("Choose a volume between 0 and 100."),
            Self::Unavailable(reason) => write!(f, "Master volume is unavailable. {reason}"),
            Self::EndpointChanged => {
                f.write_str("The default playback device changed. Reload its volume.")
            }
            Self::LevelChanged => f.write_str("The output level changed. Reload before adjusting it."),
            Self::Cancelled => f.write_str("The volume request was cancelled."),
            Self::AlreadyClaimed => f.write_str("This volume request was already handled."),
            Self::WriteFailed(reason) => write!(
                f,
                "Setting volume failed. Check the current level. {reason}"
            ),
            Self::ReadbackUnknown(reason) => write!(
                f,
                "The device accepted Set, but its current level could not be verified. {reason}"
            ),
        }
    }
}

impl std::error::Error for VolumeError {}

pub fn read_default() -> Result<MasterSnapshot, VolumeError> {
    #[cfg(windows)]
    {
        let endpoint = platform::resolve().map_err(VolumeError::Unavailable)?;
        read_snapshot(&endpoint)
    }
    #[cfg(not(windows))]
    Err(VolumeError::Unsupported)
}

/// Consume the request once, including on refusal. The caller's claim must
/// atomically admit the current host operation immediately before the write.
pub fn set_checked(
    request: &MasterRequest,
    claim: impl FnOnce() -> bool,
) -> Result<MasterAck, VolumeError> {
    #[cfg(windows)]
    {
        set_with(request, claim, platform::resolve)
    }
    #[cfg(not(windows))]
    {
        let _ = (request, claim);
        Err(VolumeError::Unsupported)
    }
}

#[cfg(any(windows, test))]
trait Endpoint {
    fn id(&self) -> &EndpointId;
    fn current_id(&self) -> Result<EndpointId, String>;
    fn read(&self) -> Result<f32, String>;
    fn write(&self, scalar: f32) -> Result<(), String>;
}

#[cfg(any(windows, test))]
fn read_snapshot(endpoint: &impl Endpoint) -> Result<MasterSnapshot, VolumeError> {
    let scalar = endpoint.read().map_err(VolumeError::Unavailable)?;
    if !(0.0..=1.0).contains(&scalar) {
        return Err(VolumeError::Unavailable("Invalid device level".into()));
    }
    let current = endpoint.current_id().map_err(VolumeError::Unavailable)?;
    if &current != endpoint.id() {
        return Err(VolumeError::EndpointChanged);
    }
    Ok(MasterSnapshot {
        endpoint: current,
        percent: (scalar * 100.0).round() as u8,
    })
}

#[cfg(any(windows, test))]
fn set_with<E: Endpoint>(
    request: &MasterRequest,
    claim: impl FnOnce() -> bool,
    resolve: impl FnOnce() -> Result<E, String>,
) -> Result<MasterAck, VolumeError> {
    if request.claimed.swap(true, Ordering::AcqRel) {
        return Err(VolumeError::AlreadyClaimed);
    }
    let endpoint = resolve().map_err(VolumeError::Unavailable)?;
    if endpoint.id() != &request.endpoint
        || endpoint.current_id().map_err(VolumeError::Unavailable)? != request.endpoint
    {
        return Err(VolumeError::EndpointChanged);
    }
    if let Some(expected) = request.expected_percent {
        if read_snapshot(&endpoint)?.percent() != expected {
            return Err(VolumeError::LevelChanged);
        }
    }
    let scalar = f32::from(request.percent) / 100.0;
    if !claim() {
        return Err(VolumeError::Cancelled);
    }
    endpoint.write(scalar).map_err(VolumeError::WriteFailed)?;
    let observed = read_snapshot(&endpoint)
        .map_err(|error| VolumeError::ReadbackUnknown(error.to_string()))?;
    Ok(MasterAck {
        requested: request.percent,
        observed,
    })
}

#[cfg(windows)]
mod platform {
    use super::{Endpoint, EndpointId};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::core::PWSTR;

    struct Apartment;

    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: exactly one successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }

    struct DeviceId(PWSTR);

    impl Drop for DeviceId {
        fn drop(&mut self) {
            // SAFETY: GetId transfers this task-allocated string to the caller.
            unsafe { CoTaskMemFree(Some(self.0.as_ptr().cast_const().cast())) };
        }
    }

    fn device_id(device: &IMMDevice) -> Result<EndpointId, String> {
        // SAFETY: the device remains live and the guard owns its output.
        let id = DeviceId(unsafe { device.GetId() }.map_err(|e| e.to_string())?);
        if id.0.is_null() {
            return Err("The playback device returned no identity".into());
        }
        // SAFETY: GetId supplies NUL-terminated UTF-16, copied before free.
        let units = unsafe { id.0.as_wide() };
        if units.is_empty() {
            return Err("The playback device returned an empty identity".into());
        }
        Ok(EndpointId(units.into()))
    }

    struct Playback {
        volume: IAudioEndpointVolume,
        devices: IMMDeviceEnumerator,
        id: EndpointId,
        // Drop both COM interfaces before balancing initialization.
        _apartment: Apartment,
    }

    pub(super) fn resolve() -> Result<impl Endpoint, String> {
        // SAFETY: match an existing MTA if the worker already belongs to one.
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let status = if initialized == RPC_E_CHANGED_MODE {
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        } else {
            initialized
        };
        status.ok().map_err(|e| e.to_string())?;
        let apartment = Apartment;
        // SAFETY: the guard keeps COM initialized for every interface below.
        let devices = unsafe {
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        }
        .map_err(|e| e.to_string())?;
        let device = unsafe { devices.GetDefaultAudioEndpoint(eRender, eMultimedia) }
            .map_err(|e| e.to_string())?;
        let id = device_id(&device)?;
        let volume = unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
            .map_err(|e| e.to_string())?;
        Ok(Playback {
            volume,
            devices,
            id,
            _apartment: apartment,
        })
    }

    impl Endpoint for Playback {
        fn id(&self) -> &EndpointId {
            &self.id
        }

        fn current_id(&self) -> Result<EndpointId, String> {
            // SAFETY: Playback retains the enumerator and its apartment.
            let device = unsafe { self.devices.GetDefaultAudioEndpoint(eRender, eMultimedia) }
                .map_err(|e| e.to_string())?;
            device_id(&device)
        }

        fn read(&self) -> Result<f32, String> {
            // SAFETY: read from the same live interface that was activated.
            unsafe { self.volume.GetMasterVolumeLevelScalar() }.map_err(|e| e.to_string())
        }

        fn write(&self, scalar: f32) -> Result<(), String> {
            // SAFETY: validated scalar in [0, 1]. No event context is required.
            unsafe {
                self.volume
                    .SetMasterVolumeLevelScalar(scalar, std::ptr::null())
            }
            .map_err(|e| e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fake<'a> {
        resolved: EndpointId,
        current: EndpointId,
        default_after_write: Option<EndpointId>,
        written: &'a Cell<Option<f32>>,
        readback: Result<f32, String>,
        fail_write: bool,
    }

    impl Endpoint for Fake<'_> {
        fn id(&self) -> &EndpointId {
            &self.resolved
        }

        fn current_id(&self) -> Result<EndpointId, String> {
            if self.written.get().is_some()
                && let Some(id) = &self.default_after_write
            {
                return Ok(id.clone());
            }
            Ok(self.current.clone())
        }

        fn read(&self) -> Result<f32, String> {
            self.readback.clone()
        }

        fn write(&self, scalar: f32) -> Result<(), String> {
            assert_eq!(self.written.replace(Some(scalar)), None);
            if self.fail_write {
                return Err("device rejected Set".into());
            }
            Ok(())
        }
    }

    fn fake(written: &Cell<Option<f32>>) -> Fake<'_> {
        let id = EndpointId(Arc::from([0x41, 0xd800]));
        Fake {
            resolved: id.clone(),
            current: id,
            default_after_write: None,
            written,
            readback: Ok(0.414),
            fail_write: false,
        }
    }

    #[test]
    fn relative_master_request_rejects_changed_level_before_claim() {
        let written = Cell::new(None);
        let mut device = fake(&written);
        let snapshot = read_snapshot(&device).unwrap();
        let relative = snapshot.relative_request(42).unwrap();
        device.readback = Ok(0.60);
        assert_eq!(set_with(&relative, || panic!("stale level admitted"), || Ok(device)), Err(VolumeError::LevelChanged));
        assert_eq!(written.get(), None);
        let absolute = snapshot.request(42).unwrap();
        let mut device = fake(&written);
        device.readback = Ok(0.60);
        assert!(set_with(&absolute, || true, || Ok(device)).is_ok());
        assert_eq!(written.get(), Some(0.42));
    }

    #[test]
    fn master_volume_rejects_default_change_before_claim_or_write() {
        let written = Cell::new(None);
        let mut device = fake(&written);
        let snapshot = read_snapshot(&device).unwrap();
        assert_eq!(
            snapshot.request(101).unwrap_err(),
            VolumeError::InvalidPercent
        );
        let request = snapshot.request(42).unwrap();
        device.current = EndpointId(Arc::from([0x41, 0xd801]));
        assert_eq!(
            set_with(
                &request,
                || panic!("stale endpoint was admitted"),
                || Ok(device)
            ),
            Err(VolumeError::EndpointChanged)
        );
        assert_eq!(written.get(), None);
    }

    #[test]
    fn master_volume_default_switch_after_one_write_leaves_readback_unknown() {
        let written = Cell::new(None);
        let mut original = fake(&written);
        let request = read_snapshot(&original).unwrap().request(37).unwrap();
        original.default_after_write = Some(EndpointId(Arc::from([0x42])));
        let result = set_with(&request, || true, || Ok(original));
        assert!(matches!(result, Err(VolumeError::ReadbackUnknown(_))));
        // The original endpoint rejects a second write in Fake::write.
        assert_eq!(written.get(), Some(0.37));
    }

    #[test]
    fn master_volume_cancelled_claim_is_consumed_across_clones() {
        let written = Cell::new(None);
        let request = read_snapshot(&fake(&written)).unwrap().request(0).unwrap();
        let replay = request.clone();
        assert_eq!(
            set_with(&request, || false, || Ok(fake(&written))),
            Err(VolumeError::Cancelled)
        );
        assert_eq!(
            set_with(&replay, || panic!("claim replayed"), || Ok(fake(&written))),
            Err(VolumeError::AlreadyClaimed)
        );
        assert_eq!(written.get(), None);
    }

    #[test]
    fn master_volume_ack_reports_quantized_readback_and_exact_requested_scalar() {
        let written = Cell::new(None);
        let request = read_snapshot(&fake(&written)).unwrap().request(42).unwrap();
        let ack = set_with(&request, || true, || Ok(fake(&written))).unwrap();
        assert_eq!(written.get(), Some(0.42));
        assert_eq!(ack.requested, 42);
        assert_eq!(ack.observed.percent(), 41);
        assert_eq!(
            set_with(&request, || true, || Ok(fake(&written))),
            Err(VolumeError::AlreadyClaimed)
        );
    }

    #[test]
    fn master_volume_distinguishes_write_failure_from_unknown_readback() {
        for fail_write in [true, false] {
            let written = Cell::new(None);
            let mut device = fake(&written);
            let request = read_snapshot(&device).unwrap().request(100).unwrap();
            device.fail_write = fail_write;
            device.readback = Err("device removed".into());
            let error = set_with(&request, || true, || Ok(device)).unwrap_err();
            assert_eq!(written.get(), Some(1.0));
            if fail_write {
                assert!(matches!(error, VolumeError::WriteFailed(_)));
            } else {
                assert!(matches!(error, VolumeError::ReadbackUnknown(_)));
            }
            assert_eq!(
                set_with(&request, || true, || Ok(fake(&written))),
                Err(VolumeError::AlreadyClaimed)
            );
        }
    }
}
