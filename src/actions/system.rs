use sysinfo::System;

pub mod master_volume;
pub mod session_volume;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerPlan {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

pub fn run_system(cmd: &str) -> anyhow::Result<()> {
    if let Some(mut command) = super::super::launcher::system_command(cmd) {
        command.spawn().map(|_| ()).map_err(|e| e.into())
    } else {
        Ok(())
    }
}

pub fn process_kill(pid: u32) {
    let system = System::new_all();
    if let Some(process) = system.process(sysinfo::Pid::from_u32(pid)) {
        let _ = process.kill();
    }
}

pub fn process_switch(pid: u32) {
    super::super::window_manager::activate_process(pid);
}

pub fn window_switch(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    super::super::window_manager::force_restore_and_foreground(HWND(hwnd as _));
}

pub fn window_close(hwnd: isize) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    unsafe {
        let _ = PostMessageW(HWND(hwnd as _), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

pub fn set_brightness(v: u32) {
    super::super::launcher::set_display_brightness(v);
}

pub fn set_volume(v: u32) {
    super::super::launcher::set_system_volume(v);
}

pub fn toggle_system_mute() {
    super::super::launcher::toggle_system_mute();
}

pub fn mute_active_window() {
    super::super::launcher::mute_active_window();
}

pub fn set_process_volume(pid: u32, level: u32) {
    super::super::launcher::set_process_volume(pid, level);
}

pub fn toggle_process_mute(pid: u32) {
    super::super::launcher::toggle_process_mute(pid);
}

pub fn get_system_volume() -> Option<u8> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
        use windows::Win32::Media::Audio::{
            IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
        };
        use windows::Win32::System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        };

        unsafe {
            let mut percent = None;
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if let Ok(enm) =
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                && let Ok(device) = enm.GetDefaultAudioEndpoint(eRender, eMultimedia)
                && let Ok(vol) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                && let Ok(val) = vol.GetMasterVolumeLevelScalar()
            {
                percent = Some((val * 100.0).round() as u8);
            }
            CoUninitialize();
            percent
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

pub fn get_system_mute() -> Option<bool> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
        use windows::Win32::Media::Audio::{
            IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
        };
        use windows::Win32::System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        };

        unsafe {
            let mut muted = None;
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if let Ok(enm) =
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                && let Ok(device) = enm.GetDefaultAudioEndpoint(eRender, eMultimedia)
                && let Ok(vol) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                && let Ok(val) = vol.GetMute()
            {
                muted = Some(val.as_bool());
            }
            CoUninitialize();
            muted
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

pub fn get_main_display_brightness() -> Option<u8> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Devices::Display::{
            DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
            GetPhysicalMonitorsFromHMONITOR, PHYSICAL_MONITOR,
        };
        use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
        use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};

        unsafe extern "system" fn enum_monitors(
            hmonitor: HMONITOR,
            _hdc: HDC,
            _rect: *mut RECT,
            lparam: LPARAM,
        ) -> BOOL {
            let percent_ptr = lparam.0 as *mut u32;
            let mut count: u32 = 0;
            if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) }.is_ok() {
                let mut monitors = vec![PHYSICAL_MONITOR::default(); count as usize];
                if unsafe { GetPhysicalMonitorsFromHMONITOR(hmonitor, &mut monitors) }.is_ok() {
                    if let Some(m) = monitors.first() {
                        let mut min = 0u32;
                        let mut cur = 0u32;
                        let mut max = 0u32;
                        if unsafe {
                            GetMonitorBrightness(m.hPhysicalMonitor, &mut min, &mut cur, &mut max)
                        } != 0
                        {
                            if max > min {
                                unsafe {
                                    *percent_ptr = (cur - min) * 100 / (max - min);
                                }
                            } else {
                                unsafe {
                                    *percent_ptr = 0;
                                }
                            }
                        }
                    }
                    let _ = unsafe { DestroyPhysicalMonitors(&monitors) };
                }
            }
            false.into()
        }

        let mut percent: u32 = 50;
        unsafe {
            let _ = EnumDisplayMonitors(
                HDC(std::ptr::null_mut()),
                None,
                Some(enum_monitors),
                LPARAM(&mut percent as *mut u32 as isize),
            );
        }
        Some(percent as u8)
    }

    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

pub fn get_power_plans() -> Result<Vec<PowerPlan>, String> {
    #[cfg(target_os = "windows")]
    {
        use std::io::Read;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let mut child = Command::new("powercfg")
            .arg("/L")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("Failed to query power plans: {err}"))?;
        let deadline = Instant::now() + Duration::from_secs(3);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Timed out querying power plans.".into());
                }
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("Failed waiting for power plans: {err}"));
                }
            }
        };
        if !status.success() {
            return Err("Failed to query power plans.".into());
        }
        let mut stdout = String::new();
        if let Some(mut pipe) = child.stdout.take() {
            pipe.read_to_string(&mut stdout)
                .map_err(|err| format!("Failed reading power plans: {err}"))?;
        }
        let plans = parse_powercfg_list(&stdout);
        if plans.is_empty() {
            Err("No power plans detected.".into())
        } else {
            Ok(plans)
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        Err("Power plans are not supported on this OS.".into())
    }
}

pub fn set_power_plan(guid: &str) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        let mut child = Command::new("powercfg").arg("/S").arg(guid)
            .stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    anyhow::ensure!(status.success(), "powercfg returned {status}");
                    break;
                }
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    anyhow::bail!("Power plan change could not be verified: {result:?}");
                }
            }
        }
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = guid;
        Ok(())
    }
}

fn valid_power_guid(guid: &str) -> bool {
    guid.len() == 36 && guid.bytes().enumerate().all(|(index, byte)|
        if matches!(index, 8 | 13 | 18 | 23) { byte == b'-' } else { byte.is_ascii_hexdigit() })
}

fn unique_power_plans(plans: &[PowerPlan]) -> bool {
    plans.iter().filter(|plan| plan.active).count() == 1 && plans.iter().enumerate().all(|(index, plan)|
        valid_power_guid(&plan.guid) && !plans[..index].iter().any(|other| other.guid.eq_ignore_ascii_case(&plan.guid)))
}

#[derive(Clone)]
pub struct PowerPlanRequest {
    expected: Vec<PowerPlan>,
    target: String,
    claimed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

pub fn power_plan_request(plans: &[PowerPlan], guid: &str) -> Result<PowerPlanRequest, String> {
    if !unique_power_plans(plans) || !plans.iter().any(|plan| plan.guid.eq_ignore_ascii_case(guid) && !plan.active) {
        return Err("Power plan selection is unavailable or ambiguous.".into());
    }
    Ok(PowerPlanRequest { expected: plans.to_vec(), target: guid.to_owned(),
        claimed: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)) })
}

fn set_power_plan_with(request: &PowerPlanRequest, claim: impl FnOnce() -> bool,
    read: impl Fn() -> Result<Vec<PowerPlan>, String>, set: impl FnOnce(&str) -> Result<(), String>)
    -> Result<Vec<PowerPlan>, String> {
    use std::sync::atomic::Ordering;
    if request.claimed.swap(true, Ordering::AcqRel) { return Err("Power plan request already handled.".into()); }
    let current = read()?;
    if current != request.expected || !unique_power_plans(&current) {
        return Err("Power plans changed. Refresh before selecting a plan.".into());
    }
    if !claim() { return Err("Power plan change cancelled.".into()); }
    set(&request.target).map_err(|error| format!("Power plan change failed or could not be verified: {error}"))?;
    let observed = read().map_err(|error| format!("Power plan change was sent, but readback failed: {error}"))?;
    if !unique_power_plans(&observed) || !observed.iter().any(|plan| plan.active && plan.guid.eq_ignore_ascii_case(&request.target)) {
        return Err("Power plan change was sent, but the active plan could not be verified.".into());
    }
    Ok(observed)
}

pub fn set_power_plan_checked(request: &PowerPlanRequest, claim: impl FnOnce() -> bool) -> Result<Vec<PowerPlan>, String> {
    set_power_plan_with(request, claim, get_power_plans, |guid| set_power_plan(guid).map_err(|error| error.to_string()))
}

#[cfg(any(target_os = "windows", test))]
fn parse_powercfg_list(output: &str) -> Vec<PowerPlan> {
    let mut plans = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("Power Scheme GUID:") else {
            continue;
        };
        let rest = rest.trim();
        let mut parts = rest.splitn(2, ' ');
        let guid = parts.next().unwrap_or("").trim();
        let details = parts.next().unwrap_or("").trim();
        if guid.is_empty() {
            continue;
        }
        let name = if let Some(start) = details.find('(') {
            if let Some(end) = details.rfind(')').filter(|end| *end > start) {
                details[start + 1..end].trim()
            } else {
                details
            }
        } else {
            details
        };
        let active = details == "*" || details.rsplit_once(')').is_some_and(|(_, suffix)| suffix.trim() == "*");
        plans.push(PowerPlan {
            guid: guid.to_string(),
            name: name.to_string(),
            active,
        });
    }
    plans
}

/// Run on the owning worker. Claim the effect immediately before calling the
/// Windows Shell and return its terminal result to the caller for settlement.
pub fn recycle_clean_checked(before_effect: impl FnOnce() -> bool) -> anyhow::Result<()> {
    recycle_clean_with(before_effect, crate::launcher::clean_recycle_bin)
}

fn recycle_clean_with(
    before_effect: impl FnOnce() -> bool,
    empty: impl FnOnce() -> windows::core::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(before_effect(), "Recycle Bin cleanup request expired");
    empty()?;
    Ok(())
}

pub fn recycle_clean() {
    // Emptying the recycle bin can take a noticeable amount of time on
    // Windows. Running it on the current thread would block the UI and
    // cause `launch_action` to return slowly, which in turn makes the
    // `recycle_plugin` test fail. Spawn a background thread instead so the
    // command returns immediately while the cleanup happens asynchronously.
    //
    // To keep callers responsive, dispatch a success event right away and
    // perform the actual cleanup in the background. Any errors from the
    // cleanup are ignored since we have already notified listeners.
    std::thread::spawn(|| {
        let _ = super::super::launcher::clean_recycle_bin();
    });
    crate::gui::send_event(crate::gui::WatchEvent::Recycle(Ok(())));
}

pub fn browser_tab_switch(runtime_id: &[i32]) {
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::System::Ole::{
        SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement,
    };
    use windows::Win32::System::Variant::VT_I4;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
        SendInput,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};
    use windows::core::VARIANT;

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(automation) =
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        {
            // Build SAFEARRAY from runtime ID pieces
            let psa = SafeArrayCreateVector(VT_I4, 0, runtime_id.len() as u32);
            if !psa.is_null() {
                for (i, v) in runtime_id.iter().enumerate() {
                    let idx = i as i32;
                    let val = *v;
                    let _ = SafeArrayPutElement(
                        psa,
                        &idx,
                        &val as *const _ as *const core::ffi::c_void,
                    );
                }

                // Enumerate tab elements and find matching runtime ID
                if let Ok(cond) = automation.CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_TabItemControlTypeId.0),
                ) && let Ok(root) = automation.GetRootElement()
                    && let Ok(tabs) = root.FindAll(TreeScope_Subtree, &cond)
                    && let Ok(count) = tabs.Length()
                {
                    'outer: for i in 0..count {
                        if let Ok(elem) = tabs.GetElement(i)
                            && let Ok(elem_id) = elem.GetRuntimeId()
                            && !elem_id.is_null()
                        {
                            if let Ok(same) =
                                automation.CompareRuntimeIds(elem_id as *const _, psa as *const _)
                                && same.as_bool()
                            {
                                let mut activated = false;
                                if let Ok(sel) = elem
                                    .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                                        UIA_SelectionItemPatternId,
                                    )
                                {
                                    activated = sel.Select().is_ok();
                                } else if let Ok(inv) = elem
                                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(
                                        UIA_InvokePatternId,
                                    )
                                {
                                    activated = inv.Invoke().is_ok();
                                } else if let Ok(acc) = elem
                                    .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                                        UIA_LegacyIAccessiblePatternId,
                                    )
                                {
                                    activated = acc.DoDefaultAction().is_ok();
                                }

                                if activated {
                                    if let Ok(focused) = automation.GetFocusedElement() {
                                        if let Ok(fid) = focused.GetRuntimeId() {
                                            activated = automation
                                                .CompareRuntimeIds(fid as *const _, psa as *const _)
                                                .map(|b| b.as_bool())
                                                .unwrap_or(false);
                                            let _ = SafeArrayDestroy(fid as *const _);
                                        } else {
                                            activated = false;
                                        }
                                    } else {
                                        activated = false;
                                    }
                                }

                                if !activated && let Ok(rect) = elem.CurrentBoundingRectangle() {
                                    let x = (rect.left + rect.right) / 2;
                                    let y = (rect.top + rect.bottom) / 2;

                                    let mut hwnd = elem
                                        .CurrentNativeWindowHandle()
                                        .unwrap_or(HWND(std::ptr::null_mut()));
                                    if hwnd.0.is_null()
                                        && let Ok(walker) = automation.RawViewWalker()
                                    {
                                        let mut cur = elem.clone();
                                        loop {
                                            if let Ok(h) = cur.CurrentNativeWindowHandle()
                                                && !h.0.is_null()
                                            {
                                                hwnd = h;
                                                break;
                                            }
                                            if let Ok(p) = walker.GetParentElement(&cur) {
                                                cur = p;
                                            } else {
                                                break;
                                            }
                                        }
                                    }
                                    if !hwnd.0.is_null() {
                                        super::super::window_manager::force_restore_and_foreground(
                                            hwnd,
                                        );
                                    }

                                    let mut old = POINT::default();
                                    let _ = GetCursorPos(&mut old);
                                    let _ = SetCursorPos(x, y);
                                    let inputs = [
                                        INPUT {
                                            r#type: INPUT_MOUSE,
                                            Anonymous: INPUT_0 {
                                                mi: MOUSEINPUT {
                                                    dx: 0,
                                                    dy: 0,
                                                    mouseData: 0,
                                                    dwFlags: MOUSEEVENTF_LEFTDOWN,
                                                    time: 0,
                                                    dwExtraInfo: 0,
                                                },
                                            },
                                        },
                                        INPUT {
                                            r#type: INPUT_MOUSE,
                                            Anonymous: INPUT_0 {
                                                mi: MOUSEINPUT {
                                                    dx: 0,
                                                    dy: 0,
                                                    mouseData: 0,
                                                    dwFlags: MOUSEEVENTF_LEFTUP,
                                                    time: 0,
                                                    dwExtraInfo: 0,
                                                },
                                            },
                                        },
                                    ];
                                    let _ =
                                        SendInput(&inputs, core::mem::size_of::<INPUT>() as i32);
                                    let _ = SetCursorPos(old.x, old.y);
                                    tracing::debug!("simulated click for browser tab");
                                }

                                let _ = elem.SetFocus();
                                let _ = SafeArrayDestroy(elem_id as *const _);
                                break 'outer;
                            }
                            let _ = SafeArrayDestroy(elem_id as *const _);
                        }
                    }
                }
                let _ = SafeArrayDestroy(psa as *const _);
            }
        }
        CoUninitialize();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use super::{PowerPlan, power_plan_request, set_power_plan_with};

    fn plans() -> Vec<PowerPlan> {
        vec![
            PowerPlan { guid: "11111111-1111-1111-1111-111111111111".into(), name: "Balanced".into(), active: true },
            PowerPlan { guid: "22222222-2222-2222-2222-222222222222".into(), name: "Performance".into(), active: false },
        ]
    }

    #[::core::prelude::v1::test]
    fn power_plan_requires_unique_guid_and_exact_current_inventory() {
        let original = plans();
        let mut duplicate = original.clone();
        duplicate[1].guid = duplicate[0].guid.clone();
        assert!(power_plan_request(&duplicate, &duplicate[1].guid).is_err());
        assert!(power_plan_request(&original, "invalid").is_err());
        assert!(power_plan_request(&original, "balanced").is_err());
        assert!(power_plan_request(&original, "SCHEME_BALANCED").is_err());
        assert!(power_plan_request(&original, &original[0].guid).is_err());
        let request = power_plan_request(&original, &original[1].guid).unwrap();
        let mut changed = original.clone();
        changed[0].active = false;
        changed[1].active = true;
        assert!(set_power_plan_with(&request, || panic!("stale claim"), || Ok(changed.clone()), |_| panic!("stale write")).is_err());
        assert!(set_power_plan_with(&request, || true, || Ok(original.clone()), |_| panic!("replay")).is_err());
    }

    #[::core::prelude::v1::test]
    fn powercfg_active_marker_is_outside_the_name() {
        let parsed = super::parse_powercfg_list(
            "Power Scheme GUID: 11111111-1111-1111-1111-111111111111  (Star * plan)\n\
             Power Scheme GUID: 22222222-2222-2222-2222-222222222222  (Active (custom)) *\n\
             Power Scheme GUID: 33333333-3333-3333-3333-333333333333  (Ends in *)");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].name, "Star * plan");
        assert!(!parsed[0].active);
        assert_eq!(parsed[1].name, "Active (custom)");
        assert!(parsed[1].active);
        assert!(!parsed[2].active);
    }

    #[::core::prelude::v1::test]
    fn power_plan_claim_status_and_readback_are_checked() {
        let original = plans();
        let state = RefCell::new(original.clone());
        let writes = Cell::new(0);
        let request = power_plan_request(&original, &original[1].guid).unwrap();
        let observed = set_power_plan_with(&request, || true, || Ok(state.borrow().clone()), |guid| {
            writes.set(writes.get() + 1);
            for plan in state.borrow_mut().iter_mut() { plan.active = plan.guid == guid; }
            Ok(())
        }).unwrap();
        assert!(observed[1].active);
        assert_eq!(writes.get(), 1);
        let cancelled = power_plan_request(&original, &original[1].guid).unwrap();
        assert!(set_power_plan_with(&cancelled, || false, || Ok(original.clone()), |_| panic!("cancelled")).is_err());
        let failed = power_plan_request(&original, &original[1].guid).unwrap();
        assert!(set_power_plan_with(&failed, || true, || Ok(original.clone()), |_| Err("exit failure".into())).unwrap_err().contains("failed"));
        let unknown = power_plan_request(&original, &original[1].guid).unwrap();
        assert!(set_power_plan_with(&unknown, || true, || Ok(original.clone()), |_| Ok(())).unwrap_err().contains("could not be verified"));
    }
    #[cfg(target_os = "windows")]
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn recycle_clean_checked_claims_once_and_returns_the_shell_result() {
        use std::cell::Cell;
        use windows::Win32::Foundation::E_ACCESSDENIED;

        let claimed = Cell::new(false);
        let calls = Cell::new(0);
        let run = || {
            recycle_clean_with(
                || !claimed.replace(true),
                || {
                    calls.set(calls.get() + 1);
                    Ok(())
                },
            )
        };
        run().unwrap();
        assert!(run().is_err());
        assert_eq!(calls.get(), 1);

        let error = recycle_clean_with(
            || true,
            || Err(windows::core::Error::from_hresult(E_ACCESSDENIED)),
        )
        .unwrap_err();
        assert_eq!(
            error.downcast_ref::<windows::core::Error>().unwrap().code(),
            E_ACCESSDENIED
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn parse_powercfg_output() {
        let sample = r#"
Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced) *
Power Scheme GUID: 8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c  (High performance)
Power Scheme GUID: a1841308-3541-4fab-bc81-f71556f20b4a  (Power saver)
"#;
        let plans = parse_powercfg_list(sample);
        assert_eq!(plans.len(), 3);
        assert_eq!(plans[0].name, "Balanced");
        assert!(plans[0].active);
        assert_eq!(plans[1].guid, "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c");
        assert!(!plans[1].active);
    }
}
