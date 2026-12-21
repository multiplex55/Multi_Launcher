use sysinfo::System;

#[derive(Clone)]
pub struct ProcessVolume {
    pub pid: u32,
    pub name: String,
    pub value: u8,
    pub muted: bool,
}

impl ProcessVolume {
    /// Returns an action string to toggle mute if the process is currently muted.
    /// The caller is responsible for dispatching the action if returned.
    pub fn slider_changed(&mut self) -> Option<String> {
        if self.muted {
            self.muted = false;
            Some(format!("volume:pid_toggle_mute:{}", self.pid))
        } else {
            None
        }
    }
}

pub fn get_system_volume() -> Option<u8> {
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

/// A read-only audio session observation. A missing mute value is distinct from unmuted.
#[derive(Clone, Debug)]
pub struct ProcessVolumeObservation {
    pub pid: u32,
    pub name: String,
    pub value: u8,
    pub muted: Option<bool>,
}

pub fn get_process_volumes() -> Vec<ProcessVolume> {
    read_process_volumes_inner(false).unwrap_or_default().into_iter().map(|row| ProcessVolume {
        pid: row.pid,
        name: row.name,
        value: row.value,
        muted: row.muted.unwrap_or(false),
    }).collect()
}

pub fn read_process_volumes() -> Result<Vec<ProcessVolumeObservation>, String> {
    read_process_volumes_inner(true)
}

fn read_process_volumes_inner(strict: bool) -> Result<Vec<ProcessVolumeObservation>, String> {
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::{
        IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume,
        MMDeviceEnumerator, eMultimedia, eRender,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::core::Interface;

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: this guard exists only after a successful COM initialization on this thread.
            unsafe { CoUninitialize(); }
        }
    }
    // SAFETY: COM is initialized for this thread; match an existing MTA if necessary.
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let status = if initialized == RPC_E_CHANGED_MODE {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
    } else { initialized };
    status.ok().map_err(|error| error.to_string())?;
    let _apartment = Apartment;
    let mut entries = Vec::new();
    // SAFETY: All COM interfaces remain local and are dropped before the apartment guard.
    unsafe {
        let enm = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|error| error.to_string())?;
        let device = enm.GetDefaultAudioEndpoint(eRender, eMultimedia).map_err(|error| error.to_string())?;
        let manager = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).map_err(|error| error.to_string())?;
        let list = manager.GetSessionEnumerator().map_err(|error| error.to_string())?;
        let count = list.GetCount().map_err(|error| error.to_string())?;
        let sys = System::new_all();
        for i in 0..count {
            let observation = (|| -> Result<Option<ProcessVolumeObservation>, String> {
                let ctrl = list.GetSession(i).map_err(|error| error.to_string())?;
                let c2 = ctrl.cast::<IAudioSessionControl2>().map_err(|error| error.to_string())?;
                let pid = c2.GetProcessId().map_err(|error| error.to_string())?;
                if pid == 0 { return Ok(None); }
                let vol = ctrl.cast::<ISimpleAudioVolume>().map_err(|error| error.to_string())?;
                let val = vol.GetMasterVolume().map_err(|error| error.to_string())?;
                if !(0.0..=1.0).contains(&val) { return Err("Invalid process volume level".into()); }
                let name = sys.process(sysinfo::Pid::from_u32(pid))
                    .map(|p| p.name().to_string_lossy().to_string()).unwrap_or_else(|| format!("PID {pid}"));
                Ok(Some(ProcessVolumeObservation {
                    pid, name, value: (val * 100.0).round() as u8,
                    muted: vol.GetMute().ok().map(|m| m.as_bool()),
                }))
            })();
            match observation {
                Ok(Some(row)) => entries.push(row),
                Ok(None) => {},
                Err(error) if strict => return Err(error),
                Err(_) => {},
            }
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_change_unmutes() {
        let mut proc = ProcessVolume {
            pid: 1,
            name: "test".into(),
            value: 50,
            muted: true,
        };
        let action = proc.slider_changed();
        assert_eq!(action, Some("volume:pid_toggle_mute:1".to_string()));
        assert!(!proc.muted);
    }
}
