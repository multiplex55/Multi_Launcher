//! Worker-only browser tab selection. Foreground transfer belongs to the
//! launcher, which must independently check the returned native target.

use super::{WindowNativeIdentity, browser_identity, is_browser_tab};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::UI::Accessibility::*;
use windows::core::VARIANT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionError {
    Unavailable,
    Changed,
    Ambiguous,
    Unsupported,
    Revoked,
    /// Select was attempted. Do not retry or transfer focus on this result.
    Unconfirmed,
}

// Keep the same defensive runtime ID bound as Explorer's UIA adapter.
const MAX_RUNTIME_PARTS: usize = 64;

pub(super) fn runtime_id(element: &IUIAutomationElement) -> Option<Vec<i32>> {
    struct Array(*mut SAFEARRAY);
    impl Drop for Array {
        fn drop(&mut self) {
            if !self.0.is_null() {
                let _ = unsafe { SafeArrayDestroy(self.0) };
            }
        }
    }
    // GetRuntimeId transfers a one-dimensional SAFEARRAY of signed integers.
    // Check the shape and element width before copying into each i32.
    unsafe {
        let array = Array(element.GetRuntimeId().ok()?);
        if array.0.is_null()
            || SafeArrayGetDim(array.0) != 1
            || (*array.0).cbElements as usize != size_of::<i32>()
        {
            return None;
        }
        let lower = SafeArrayGetLBound(array.0, 1).ok()?;
        let upper = SafeArrayGetUBound(array.0, 1).ok()?;
        let count = usize::try_from(upper.checked_sub(lower)?.checked_add(1)?).ok()?;
        if !(1..=MAX_RUNTIME_PARTS).contains(&count) {
            return None;
        }
        let mut id = Vec::with_capacity(count);
        for index in lower..=upper {
            let mut value = 0i32;
            SafeArrayGetElement(array.0, &index, (&mut value as *mut i32).cast()).ok()?;
            id.push(value);
        }
        Some(id)
    }
}

struct Tab {
    root: IUIAutomationElement,
    element: IUIAutomationElement,
    pattern: IUIAutomationSelectionItemPattern,
}

fn unique_match<T>(
    candidates: impl Iterator<Item = Result<Option<T>, SelectionError>>,
) -> Result<T, SelectionError> {
    let mut found = None;
    for candidate in candidates {
        if let Some(item) = candidate?
            && found.replace(item).is_some()
        {
            return Err(SelectionError::Ambiguous);
        }
    }
    found.ok_or(SelectionError::Changed)
}

fn resolve(
    automation: &IUIAutomation,
    target: WindowNativeIdentity,
    expected: &[i32],
) -> Result<Tab, SelectionError> {
    use SelectionError::{Changed, Unavailable, Unsupported};
    let hwnd = HWND(target.hwnd as *mut _);
    if browser_identity(hwnd) != Some(target) {
        return Err(Changed);
    }
    // The only root is the browser HWND retained by the admitted cache row.
    unsafe {
        let root = automation.ElementFromHandle(hwnd).map_err(|_| Changed)?;
        if root.CurrentNativeWindowHandle().ok() != Some(hwnd)
            || root.CurrentProcessId().ok() != Some(target.pid as i32)
            || browser_identity(hwnd) != Some(target)
        {
            return Err(Changed);
        }
        let condition = automation
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_TabItemControlTypeId.0),
            )
            .map_err(|_| Unavailable)?;
        let candidates = root
            .FindAll(TreeScope_Subtree, &condition)
            .map_err(|_| Unavailable)?;
        let count = candidates.Length().map_err(|_| Unavailable)?;
        let element = unique_match((0..count).map(|index| {
            let node = candidates.GetElement(index).map_err(|_| Changed)?;
            if !is_browser_tab(automation, &root, &node, target) {
                return Ok(None);
            }
            let id = runtime_id(&node).ok_or(Changed)?;
            Ok((id == expected).then_some(node))
        }))?;
        let pattern = element
            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            .map_err(|_| Unsupported)?;
        if !is_browser_tab(automation, &root, &element, target)
            || runtime_id(&element).as_deref() != Some(expected)
            || browser_identity(hwnd) != Some(target)
        {
            return Err(Changed);
        }
        Ok(Tab {
            root,
            element,
            pattern,
        })
    }
}

fn select_once<T>(
    mut resolve: impl FnMut() -> Result<T, SelectionError>,
    claim: impl FnOnce() -> bool,
    select: impl FnOnce(&T) -> bool,
    same_selected: impl FnOnce(&T, &T) -> bool,
) -> Result<T, SelectionError> {
    let before = resolve()?;
    if !claim() {
        return Err(SelectionError::Revoked);
    }
    if !select(&before) {
        return Err(SelectionError::Unconfirmed);
    }
    let after = resolve().map_err(|_| SelectionError::Unconfirmed)?;
    same_selected(&before, &after)
        .then_some(after)
        .ok_or(SelectionError::Unconfirmed)
}

/// Call on the native worker using an immutable cache receipt. The final claim
/// must atomically verify current launcher authority and the exact cache row.
/// Success reports selected state only. The launcher still owns foreground.
pub(super) fn select_tab(
    target: WindowNativeIdentity,
    expected: &[i32],
    claim: impl FnOnce() -> bool,
    handoff: impl FnOnce() -> bool,
) -> Result<WindowNativeIdentity, SelectionError> {
    if !(1..=MAX_RUNTIME_PARTS).contains(&expected.len()) {
        return Err(SelectionError::Changed);
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    // Balance even S_FALSE and release every COM interface before uninitializing.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .map_err(|_| SelectionError::Unavailable)?;
    let _apartment = Apartment;
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|_| SelectionError::Unavailable)?;
    let same_selected = |before: &Tab, after: &Tab| unsafe {
        automation
            .CompareElements(&before.root, &after.root)
            .is_ok_and(|same| same.as_bool())
            && automation
                .CompareElements(&before.element, &after.element)
                .is_ok_and(|same| same.as_bool())
            && after
                .pattern
                .CurrentIsSelected()
                .is_ok_and(|selected| selected.as_bool())
            && browser_identity(HWND(target.hwnd as *mut _)) == Some(target)
    };
    let before = select_once(
        || resolve(&automation, target, expected),
        claim,
        |tab| unsafe { tab.pattern.Select().is_ok() },
        same_selected,
    )?;
    if !handoff() {
        return Err(SelectionError::Unconfirmed);
    }
    let after = resolve(&automation, target, expected).map_err(|_| SelectionError::Unconfirmed)?;
    if !same_selected(&before, &after) {
        return Err(SelectionError::Unconfirmed);
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_ambiguous_or_unreadable_matches_cannot_select() {
        use SelectionError::*;
        for (candidates, error) in [
            (vec![Ok(None)], Changed),
            (vec![Ok(Some(7)), Ok(Some(7))], Ambiguous),
            (vec![Ok(Some(7)), Err(Unavailable)], Unavailable),
            (vec![Err(Unsupported)], Unsupported),
        ] {
            assert_eq!(
                select_once(
                    || unique_match(candidates.iter().copied()),
                    || panic!("invalid target claimed"),
                    |_| panic!("invalid target selected"),
                    |_, _| false,
                ),
                Err(error)
            );
        }
    }

    #[test]
    fn refuses_revoked_claim_and_requires_current_selected_readback() {
        assert_eq!(
            select_once(|| Ok(7), || false, |_| panic!("revoked"), |_, _| true),
            Err(SelectionError::Revoked)
        );
        for (readback, success) in [
            (Ok((7, true)), true),
            (Ok((7, false)), false),
            (Ok((8, true)), false),
            (Err(SelectionError::Changed), false),
        ] {
            let mut snapshots = [Ok((7, false)), readback].into_iter();
            let result = select_once(
                || snapshots.next().unwrap(),
                || true,
                |_| true,
                |before, after| before.0 == after.0 && after.1,
            );
            assert_eq!(
                result.map(|_| ()),
                if success {
                    Ok(())
                } else {
                    Err(SelectionError::Unconfirmed)
                }
            );
        }
    }
}
