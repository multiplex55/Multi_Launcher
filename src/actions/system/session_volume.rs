//! Exact-session volume mutations on the default playback endpoint.
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Identity { endpoint: Vec<u16>, instance: Vec<u16>, pid: u32, birth: u64 }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSnapshot { identity: Identity, pub name: String, pub value: u8, pub muted: Option<bool> }
impl SessionSnapshot {
    pub fn same_session(&self, other: &Self) -> bool { self.identity == other.identity }
    pub fn pid(&self) -> u32 { self.identity.pid }
    pub fn request(&self, action: SessionAction) -> Result<SessionRequest, String> {
        match action {
            SessionAction::Level(value) if value > 100 => return Err("Invalid level".into()),
            SessionAction::Mute(_) if self.muted.is_none() => return Err("Mute state unavailable".into()),
            _ => {}
        }
        Ok(SessionRequest { basis: self.clone(), action, claimed: Arc::new(AtomicBool::new(false)) })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionAction { Level(u8), Mute(bool) }
pub struct SessionRequest { basis: SessionSnapshot, action: SessionAction, claimed: Arc<AtomicBool> }

trait Session {
    fn active_pid(&self) -> Result<Option<u32>, String>;
    fn instance(&self) -> Result<Vec<u16>, String>;
    fn snapshot(&self) -> Result<SessionSnapshot, String>;
    fn write(&self, action: SessionAction) -> Result<(), String>;
}

#[cfg(test)]
fn select(rows: &[SessionSnapshot], basis: &SessionSnapshot) -> Result<usize, String> {
    let mut matches = rows.iter().enumerate().filter(|(_, row)| row.identity.endpoint == basis.identity.endpoint && row.identity.instance == basis.identity.instance);
    let (index, row) = matches.next().ok_or("Audio session disappeared")?;
    if matches.next().is_some() || row.identity != basis.identity { return Err("Ambiguous or changed audio session".into()); }
    Ok(index)
}
fn exact_instance<'a, S: Session>(sessions: &'a [S], instance: &[u16]) -> Result<&'a S, String> {
    let mut matches = sessions.iter().filter(|session| session.instance().is_ok_and(|candidate| candidate == instance));
    let selected = matches.next().ok_or("Audio session disappeared")?;
    if matches.next().is_some() { return Err("Ambiguous audio session".into()); }
    Ok(selected)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForegroundTarget { hwnd: usize, pid: u32, tid: u32, birth: u64 }

impl ForegroundTarget {
    #[cfg(windows)]
    pub fn capture(hwnd: usize, pid: u32, tid: u32) -> Result<Self, String> {
        let target = platform::foreground_target()?;
        if (target.hwnd, target.pid, target.tid) != (hwnd, pid, tid) { return Err("Foreground changed".into()); }
        Ok(target)
    }
}

fn active_basis(sessions: &[impl Session], target: ForegroundTarget, basis: &SessionSnapshot) -> Result<(), String> {
    if target.pid != basis.identity.pid || target.birth != basis.identity.birth { return Err("Foreground process identity changed".into()); }
    let mut matched = 0;
    for session in sessions {
        if session.active_pid()? == Some(target.pid) { matched += 1; }
    }
    if matched != 1 { return Err("Foreground process does not own exactly one live audio session".into()); }
    let live = exact_instance(sessions, &basis.identity.instance)?.snapshot()?;
    if live.identity != basis.identity { return Err("Foreground audio session changed".into()); }
    Ok(())
}

fn mute_active_with(request: &SessionRequest, target: ForegroundTarget, sessions: &[impl Session], foreground: impl Fn() -> Result<ForegroundTarget, String>, endpoint_current: impl Fn() -> Result<bool, String>, claim: impl FnOnce() -> bool) -> Result<SessionSnapshot, String> {
    if request.action != SessionAction::Mute(true) { return Err("Mute Active only sets mute".into()); }
    if foreground()? != target { return Err("Foreground changed".into()); }
    active_basis(sessions, target, &request.basis)?;
    write_checked(request, sessions, endpoint_current, || foreground().is_ok_and(|live| live == target) && claim())
}

#[cfg(windows)]
pub fn mute_active_checked(request: &SessionRequest, target: ForegroundTarget, claim: impl FnOnce() -> bool) -> Result<SessionSnapshot, String> {
    if request.claimed.swap(true, Ordering::AcqRel) { return Err("Session request already handled".into()); }
    let owner = platform::Owner::open()?;
    if owner.unavailable != 0 { return Err("Foreground audio session uniqueness unavailable".into()); }
    mute_active_with(request, target, &owner.sessions, platform::foreground_target, || owner.current(), claim)
}

#[derive(Default)]
pub struct SessionScan {
    pub rows: Vec<SessionSnapshot>,
    pub unavailable: usize,
}

fn scan(sessions: &[impl Session]) -> SessionScan {
    let mut output = SessionScan::default();
    for session in sessions {
        let row = session.snapshot();
        match row {
            Ok(row) if exact_instance(sessions, &row.identity.instance).is_ok() => output.rows.push(row),
            _ => output.unavailable += 1,
        }
    }
    output
}

fn write_checked(request: &SessionRequest, sessions: &[impl Session], endpoint_current: impl Fn() -> Result<bool, String>, claim: impl FnOnce() -> bool) -> Result<SessionSnapshot, String> {
    let selected = exact_instance(sessions, &request.basis.identity.instance)?;
    let live = selected.snapshot()?;
    if live.identity != request.basis.identity || !endpoint_current()? { return Err("Audio session or endpoint changed".into()); }
    let basis_current = match request.action { SessionAction::Level(_) => live.value == request.basis.value, SessionAction::Mute(_) => live.muted.is_some() && live.muted == request.basis.muted };
    if !basis_current { return Err("Audio session level or mute changed; refresh before adjusting".into()); }
    if !claim() { return Err("Session request cancelled".into()); }
    selected.write(request.action).map_err(|error| format!("Session write failed: {error}"))?;
    let observed = selected.snapshot().map_err(|error| format!("Session write accepted; readback unavailable: {error}"))?;
    if observed.identity != request.basis.identity || !endpoint_current().unwrap_or(false) || matches!(request.action, SessionAction::Mute(_)) && observed.muted.is_none() {
        return Err("Session write accepted; current readback unavailable".into());
    }
    Ok(observed)
}

#[cfg(windows)]
pub fn read_default() -> Result<SessionScan, String> {
    let owner = platform::Owner::open()?;
    let mut rows = scan(&owner.sessions);
    rows.unavailable += owner.unavailable;
    if !owner.current()? { return Err("Default endpoint changed".into()); }
    Ok(rows)
}

#[cfg(windows)]
pub fn set_checked(request: &SessionRequest, claim: impl FnOnce() -> bool) -> Result<SessionSnapshot, String> {
    if request.claimed.swap(true, Ordering::AcqRel) { return Err("Session request already handled".into()); }
    let owner = platform::Owner::open()?;
    write_checked(request, &owner.sessions, || owner.current(), claim)
}

#[cfg(windows)]
mod platform {
    use super::*;
    use windows::{core::{Interface, PWSTR}, Win32::{Foundation::{RPC_E_CHANGED_MODE, CloseHandle, FILETIME}, Media::Audio::{IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator, ISimpleAudioVolume, AudioSessionStateExpired, eRender, eMultimedia}, System::{Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance, CoTaskMemFree, CLSCTX_ALL}, Threading::{OpenProcess, GetProcessTimes, PROCESS_QUERY_LIMITED_INFORMATION}}}};
    struct Apartment;
    impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize() } } }
    struct Allocated(PWSTR);
    impl Drop for Allocated { fn drop(&mut self) { unsafe { CoTaskMemFree(Some(self.0.as_ptr().cast_const().cast())) } } }
    fn units(value: PWSTR) -> Result<Vec<u16>, String> {
        let value = Allocated(value);
        if value.0.is_null() { return Err("Audio identity absent".into()); }
        let units = unsafe { value.0.as_wide() }.to_vec();
        if units.is_empty() { return Err("Audio identity empty".into()); }
        Ok(units)
    }
    fn birth(pid: u32) -> Result<u64, String> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map_err(|e| e.to_string())?;
        let (mut created, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let result = unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) };
        let _ = unsafe { CloseHandle(handle) };
        result.map_err(|e| e.to_string())?;
        if exited.dwHighDateTime != 0 || exited.dwLowDateTime != 0 { return Err("Session process exited".into()); }
        Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
    pub(super) fn foreground_target() -> Result<ForegroundTarget, String> {
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, IsWindow};
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() || !unsafe { IsWindow(hwnd) }.as_bool() { return Err("Foreground unavailable".into()); }
        let mut pid = 0;
        let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 || tid == 0 { return Err("Foreground process unavailable".into()); }
        let birth = birth(pid)?;
        let mut current_pid = 0;
        if unsafe { GetForegroundWindow() } != hwnd || unsafe { GetWindowThreadProcessId(hwnd, Some(&mut current_pid)) } != tid || current_pid != pid {
            return Err("Foreground changed".into());
        }
        Ok(ForegroundTarget { hwnd: hwnd.0 as usize, pid, tid, birth })
    }
    fn pid(control: &IAudioSessionControl2) -> Result<u32, String> {
        let mut pid = 0;
        // The high-level wrapper discards successful nonzero HRESULTs, including AUDCLNT_S_NO_SINGLE_PROCESS.
        let status = unsafe { (Interface::vtable(control).GetProcessId)(Interface::as_raw(control), &mut pid) };
        if status.0 != 0 { return Err(format!("No exact single-process audio identity ({status:?})")); }
        Ok(pid)
    }
    pub(super) struct Live { control: IAudioSessionControl2, volume: Option<ISimpleAudioVolume>, endpoint: Vec<u16>, name: String }
    impl Session for Live {
        fn active_pid(&self) -> Result<Option<u32>, String> {
            if unsafe { self.control.GetState() }.map_err(|e| e.to_string())? == AudioSessionStateExpired { return Ok(None); }
            pid(&self.control).map(Some)
        }
        fn instance(&self) -> Result<Vec<u16>, String> {
            units(unsafe { self.control.GetSessionInstanceIdentifier() }.map_err(|e| e.to_string())?)
        }
        fn snapshot(&self) -> Result<SessionSnapshot, String> {
            if unsafe { self.control.GetState() }.map_err(|e| e.to_string())? == AudioSessionStateExpired { return Err("Audio session expired".into()); }
            let pid = pid(&self.control)?;
            if pid == 0 { return Err("Audio session has no process".into()); }
            let instance = self.instance()?;
            let birth = birth(pid)?;
            let volume = self.volume.as_ref().ok_or("Session volume unavailable")?;
            let value = unsafe { volume.GetMasterVolume() }.map_err(|e| e.to_string())?;
            if !(0.0..=1.0).contains(&value) { return Err("Invalid audio session level".into()); }
            let muted = unsafe { volume.GetMute() }.ok().map(|value| value.as_bool());
            if unsafe { self.control.GetState() }.map_err(|e| e.to_string())? == AudioSessionStateExpired { return Err("Audio session expired".into()); }
            Ok(SessionSnapshot { identity: Identity { endpoint: self.endpoint.clone(), instance, pid, birth }, name: self.name.clone(), value: (value * 100.0).round() as u8, muted })
        }
        fn write(&self, action: SessionAction) -> Result<(), String> {
            if unsafe { self.control.GetState() }.map_err(|e| e.to_string())? == AudioSessionStateExpired { return Err("Audio session expired".into()); }
            let volume = self.volume.as_ref().ok_or("Session volume unavailable")?;
            unsafe { match action { SessionAction::Level(value) => volume.SetMasterVolume(f32::from(value) / 100.0, std::ptr::null()), SessionAction::Mute(value) => volume.SetMute(value, std::ptr::null()) } }.map_err(|e| e.to_string())
        }
    }
    pub(super) struct Owner { pub sessions: Vec<Live>, pub unavailable: usize, devices: IMMDeviceEnumerator, endpoint: Vec<u16>, _apartment: Apartment }
    impl Owner {
        pub(super) fn open() -> Result<Self, String> {
            // All audio COM interfaces are kept on the calling worker; balance only successful initialization.
            let status = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let status = if status == RPC_E_CHANGED_MODE { unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) } } else { status };
            status.ok().map_err(|e| e.to_string())?;
            let apartment = Apartment;
            let devices = unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(|e| e.to_string())?;
            let device = unsafe { devices.GetDefaultAudioEndpoint(eRender, eMultimedia) }.map_err(|e| e.to_string())?;
            let endpoint = units(unsafe { device.GetId() }.map_err(|e| e.to_string())?)?;
            let manager = unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }.map_err(|e| e.to_string())?;
            let list = unsafe { manager.GetSessionEnumerator() }.map_err(|e| e.to_string())?;
            let count = unsafe { list.GetCount() }.map_err(|e| e.to_string())?;
            let system = sysinfo::System::new_all();
            let mut sessions = Vec::new();
            let mut unavailable = 0;
            for index in 0..count {
                let Ok(raw) = (unsafe { list.GetSession(index) }) else { unavailable += 1; continue; };
                let Ok(control) = raw.cast::<IAudioSessionControl2>() else { unavailable += 1; continue; };
                let pid = pid(&control).ok();
                if pid == Some(0) { continue; }
                let volume = raw.cast::<ISimpleAudioVolume>().ok();
                let name = pid.map(|pid| system.process(sysinfo::Pid::from_u32(pid)).map(|p| p.name().to_string_lossy().into_owned()).unwrap_or_else(|| format!("PID {pid}"))).unwrap_or_else(|| "Unknown process".into());
                sessions.push(Live { control, volume, endpoint: endpoint.clone(), name });
            }
            Ok(Self { sessions, unavailable, devices, endpoint, _apartment: apartment })
        }
        pub(super) fn current(&self) -> Result<bool, String> {
            let device = unsafe { self.devices.GetDefaultAudioEndpoint(eRender, eMultimedia) }.map_err(|e| e.to_string())?;
            Ok(units(unsafe { device.GetId() }.map_err(|e| e.to_string())?)? == self.endpoint)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    fn row() -> SessionSnapshot { SessionSnapshot { identity: Identity { endpoint: vec![1], instance: vec![2], pid: 3, birth: 4 }, name: "app".into(), value: 40, muted: Some(false) } }
    struct Fake { state: RefCell<SessionSnapshot>, writes: Cell<u32>, write_failed: bool, readback_failed: bool, unavailable: bool }
    impl Fake { fn new(state: SessionSnapshot) -> Self { Self { state: RefCell::new(state), writes: Cell::new(0), write_failed: false, readback_failed: false, unavailable: false } } }
    impl Session for Fake {
        fn active_pid(&self) -> Result<Option<u32>, String> { if self.unavailable { return Err("session unavailable".into()); } Ok(Some(self.state.borrow().identity.pid)) }
        fn instance(&self) -> Result<Vec<u16>, String> { Ok(self.state.borrow().identity.instance.clone()) }
        fn snapshot(&self) -> Result<SessionSnapshot, String> {
            if self.unavailable { return Err("expired or inaccessible".into()); }
            if self.readback_failed && self.writes.get() > 0 { return Err("readback".into()); }
            Ok(self.state.borrow().clone())
        }
        fn write(&self, action: SessionAction) -> Result<(), String> {
            if self.write_failed { return Err("write failed".into()); }
            self.writes.set(self.writes.get() + 1);
            let mut state = self.state.borrow_mut();
            match action { SessionAction::Level(value) => state.value = value, SessionAction::Mute(value) => state.muted = Some(value) }
            Ok(())
        }
    }
    #[test]
    fn mute_active_requires_same_foreground_birth_single_session_and_never_toggles() {
        let mut basis = row();
        basis.muted = Some(true);
        let target = ForegroundTarget { hwnd: 11, pid: basis.pid(), tid: 12, birth: basis.identity.birth };
        let mut wrong = target;
        wrong.birth += 1;
        let request = basis.request(SessionAction::Mute(true)).unwrap();
        let live = [Fake::new(basis.clone())];
        assert!(mute_active_with(&request, target, &live, || Ok(wrong), || Ok(true), || panic!("changed foreground admitted")).is_err());
        assert!(mute_active_with(&request, wrong, &live, || Ok(wrong), || Ok(true), || panic!("reused PID admitted")).is_err());
        let calls = Cell::new(0);
        assert!(mute_active_with(&request, target, &live, || { let call = calls.get(); calls.set(call + 1); Ok(if call == 0 { target } else { wrong }) }, || Ok(true), || panic!("late foreground change admitted")).is_err());
        assert_eq!(live[0].writes.get(), 0);
        let mut duplicate = basis.clone(); duplicate.identity.instance.push(3);
        let duplicate_live = [Fake::new(basis.clone()), Fake::new(duplicate)];
        assert!(mute_active_with(&request, target, &duplicate_live, || Ok(target), || Ok(true), || panic!("ambiguous process admitted")).is_err());
        let observed = mute_active_with(&request, target, &live, || Ok(target), || Ok(true), || true).unwrap();
        assert_eq!(observed.muted, Some(true));
        assert_eq!(live[0].writes.get(), 1);
        request.claimed.store(true, Ordering::Release);
        #[cfg(windows)]
        assert!(mute_active_checked(&request, target, || panic!("replay admitted")).unwrap_err().contains("already handled"));
    }

    #[test]
    fn unrelated_unavailable_session_does_not_block_exact_target() {
        let target = row();
        let mut other = target.clone(); other.identity.instance.push(9);
        let mut inaccessible = Fake::new(other); inaccessible.unavailable = true;
        let sessions = [Fake::new(target.clone()), inaccessible];
        let partial_scan = scan(&sessions);
        assert_eq!(partial_scan.rows, vec![target.clone()]); assert_eq!(partial_scan.unavailable, 1);
        let request = target.request(SessionAction::Level(41)).unwrap();
        assert!(write_checked(&request, &sessions, || Ok(true), || true).is_ok());
        let mut duplicate = Fake::new(target.clone()); duplicate.unavailable = true;
        let sessions = [Fake::new(target.clone()), duplicate];
        let duplicate_scan = scan(&sessions);
        assert!(duplicate_scan.rows.is_empty()); assert_eq!(duplicate_scan.unavailable, 2);
        assert!(write_checked(&request, &sessions, || Ok(true), || panic!("duplicate admitted")).is_err());
        let mut expired = Fake::new(target); expired.unavailable = true;
        let sessions = [expired];
        assert!(write_checked(&request, &sessions, || Ok(true), || panic!("expired session admitted")).is_err());
        assert_eq!(sessions[0].writes.get(), 0);
    }

    #[test]
    fn exact_session_rejects_replacement_duplicate_pid_reuse_and_endpoint_change() {
        let old = row();
        let mut changed = old.clone(); changed.identity.birth += 1;
        assert!(select(&[changed], &old).is_err());
        assert!(select(&[old.clone(), old.clone()], &old).is_err());
        let mut changed = old.clone(); changed.identity.instance.push(3);
        assert!(select(&[changed], &old).is_err());
        let mut changed = old.clone(); changed.identity.endpoint.push(5);
        assert!(select(&[changed], &old).is_err());
        let request = old.request(SessionAction::Level(41)).unwrap();
        assert!(write_checked(&request, &[Fake::new(old)], || Ok(false), || panic!("stale endpoint admitted")).is_err());
    }
    #[test]
    fn exact_session_checks_basis_mute_and_cancel_before_write() {
        let old = row();
        let request = old.request(SessionAction::Level(41)).unwrap();
        let mut changed = old.clone(); changed.value = 55;
        let live = [Fake::new(changed)];
        assert!(write_checked(&request, &live, || Ok(true), || panic!("stale basis admitted")).is_err());
        assert_eq!(live[0].writes.get(), 0);
        let mut unknown = old.clone(); unknown.muted = None;
        assert!(unknown.request(SessionAction::Mute(true)).is_err());
        let live = [Fake::new(old.clone())];
        assert!(write_checked(&request, &live, || Ok(true), || false).is_err());
        assert_eq!(live[0].writes.get(), 0);
        let request = old.request(SessionAction::Mute(true)).unwrap();
        assert_eq!(write_checked(&request, &live, || Ok(true), || true).unwrap().muted, Some(true));
    }
    #[test]
    fn exact_session_distinguishes_failed_write_readback_and_replay() {
        let old = row();
        let request = old.request(SessionAction::Level(41)).unwrap();
        let mut live = Fake::new(old.clone()); live.write_failed = true;
        assert!(write_checked(&request, &[live], || Ok(true), || true).unwrap_err().contains("write failed"));
        let mut live = Fake::new(old); live.readback_failed = true;
        assert!(write_checked(&request, &[live], || Ok(true), || true).unwrap_err().contains("readback unavailable"));
        request.claimed.store(true, Ordering::Release);
        #[cfg(windows)]
        assert!(set_checked(&request, || panic!("replay admitted")).unwrap_err().contains("already handled"));
    }
}
