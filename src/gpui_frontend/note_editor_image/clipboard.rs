//! Checked, bounded clipboard input for the Note source editor.
use multi_launcher::image_compare::{
    DecodedClipboardRaster, decode_clipboard_dib, decode_clipboard_png,
};
use multi_launcher::platform::protected_clipboard::ClipboardStamp;
use std::sync::{Arc, atomic::AtomicBool};

#[cfg(windows)]
const MAX_DIB_BYTES: usize = 65 * 1024 * 1024;
#[cfg(windows)]
const MAX_PNG_BYTES: usize = 64 * 1024 * 1024;
#[cfg(windows)]
const MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Probe {
    Empty,
    Text(ClipboardStamp),
    Image(ClipboardStamp),
}

pub(super) enum Content {
    Text(String),
    Image(DecodedClipboardRaster),
}

fn classify(
    private: bool,
    image: bool,
    text: bool,
    stamp: Option<ClipboardStamp>,
) -> Result<Probe, String> {
    if private {
        return Err("Private clipboard content cannot be pasted into a note.".into());
    }
    if !image && !text {
        return Ok(Probe::Empty);
    }
    let stamp = stamp.ok_or("The clipboard sequence is unavailable.")?;
    Ok(if image {
        Probe::Image(stamp)
    } else {
        Probe::Text(stamp)
    })
}

fn decode_text(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() % 2 != 0 {
        return Err("The clipboard text is malformed.".into());
    }
    let words: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|word| *word != 0)
        .collect();
    Ok(String::from_utf16_lossy(&words))
}

#[cfg(windows)]
mod native {
    use super::*;
    use multi_launcher::platform::protected_clipboard::{
        OpenClipboardFormat, checked_open_clipboard_is_ordinary, current_clipboard_stamp,
    };
    use windows::Win32::{
        Foundation::HGLOBAL,
        System::{
            DataExchange::{
                CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
                RegisterClipboardFormatW,
            },
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        },
    };

    struct Open;
    impl Open {
        fn acquire() -> Result<Self, String> {
            // SAFETY: A null owner is permitted. The guard closes a successful open.
            unsafe { OpenClipboard(None) }.map_err(|_| "The clipboard is busy.".to_owned())?;
            Ok(Self)
        }
    }
    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: This guard is created only after OpenClipboard succeeds.
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    struct Lock(HGLOBAL);
    impl Drop for Lock {
        fn drop(&mut self) {
            // SAFETY: This handle was locked while the clipboard is open.
            unsafe {
                let _ = GlobalUnlock(self.0);
            }
        }
    }

    fn image_format() -> Option<(u32, bool)> {
        // PNG retains alpha when applications also publish a DIB.
        let name = [b'P' as u16, b'N' as u16, b'G' as u16, 0];
        // SAFETY: The UTF-16 format name is terminated and lives through registration.
        let png = unsafe { RegisterClipboardFormatW(windows::core::PCWSTR(name.as_ptr())) };
        if png != 0 && unsafe { IsClipboardFormatAvailable(png).is_ok() } {
            return Some((png, true));
        }
        // SAFETY: These queries inspect format availability without requesting data.
        [17, 8]
            .into_iter()
            .find(|format| unsafe { IsClipboardFormatAvailable(*format).is_ok() })
            .map(|format| (format, false))
    }

    fn status() -> Result<OpenClipboardFormat, String> {
        checked_open_clipboard_is_ordinary().map_err(|error| error.to_string())
    }

    pub(super) fn probe() -> Result<Probe, String> {
        let _open = Open::acquire()?;
        let status = status()?;
        let private = status == OpenClipboardFormat::Private;
        let image = !private && image_format().is_some();
        classify(
            private,
            image,
            status == OpenClipboardFormat::Ordinary,
            current_clipboard_stamp(),
        )
    }

    pub(super) fn read(
        probe: Probe,
        cancelled: &AtomicBool,
        current: &dyn Fn() -> bool,
    ) -> Result<Content, String> {
        use std::sync::atomic::Ordering;
        let stamp = match probe {
            Probe::Text(stamp) | Probe::Image(stamp) => stamp,
            Probe::Empty => return Err("The clipboard has no supported content.".into()),
        };
        let active = || !cancelled.load(Ordering::Acquire) && current();
        let stale = || "The clipboard or Note editor changed. Paste again.".to_owned();
        if !active() {
            return Err(stale());
        }
        let (bytes, format, png) = {
            let _open = Open::acquire()?;
            if !active() || current_clipboard_stamp() != Some(stamp) {
                return Err(stale());
            }
            let status = status()?;
            if status == OpenClipboardFormat::Private {
                return Err("Private clipboard content cannot be pasted into a note.".into());
            }
            let format = match probe {
                Probe::Image(_) => image_format().ok_or_else(stale)?,
                Probe::Text(_) if status == OpenClipboardFormat::Ordinary => (13, false),
                _ => return Err(stale()),
            };
            let (format, png) = format;
            if !active() {
                return Err(stale());
            }
            // SAFETY: The clipboard is open, the format is available, and the
            // handle remains owned by the clipboard.
            let handle = unsafe { GetClipboardData(format) }
                .map_err(|_| "The clipboard content could not be read.".to_owned())?;
            if handle.0.is_null() {
                return Err("The clipboard content is empty.".into());
            }
            let global = HGLOBAL(handle.0);
            // SAFETY: GlobalSize inspects the provider-owned allocation.
            let size = unsafe { GlobalSize(global) };
            let valid_size = if png {
                (8..=MAX_PNG_BYTES).contains(&size)
            } else if format == 13 {
                (2..=MAX_TEXT_BYTES).contains(&size) && size % 2 == 0
            } else {
                (40..=MAX_DIB_BYTES).contains(&size)
            };
            if !valid_size {
                return Err(
                    "The clipboard content exceeds the supported size or is malformed.".into(),
                );
            }
            // SAFETY: The clipboard is open and GlobalSize bounded this allocation.
            let pointer = unsafe { GlobalLock(global) }.cast::<u8>();
            if pointer.is_null() {
                return Err("The clipboard content could not be locked.".into());
            }
            let _lock = Lock(global);
            // SAFETY: The guard holds the validated allocation locked until copying ends.
            let source = unsafe { std::slice::from_raw_parts(pointer, size) };
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(size)
                .map_err(|_| "The clipboard content could not be allocated.".to_owned())?;
            bytes.extend_from_slice(source);
            if !active() || current_clipboard_stamp() != Some(stamp) {
                return Err(stale());
            }
            (bytes, format, png)
        };
        if !active() || current_clipboard_stamp() != Some(stamp) {
            return Err(stale());
        }
        let content = if png {
            Content::Image(decode_clipboard_png(&bytes, cancelled)?)
        } else if format == 13 {
            Content::Text(decode_text(&bytes)?)
        } else {
            Content::Image(decode_clipboard_dib(&bytes, format, cancelled)?)
        };
        if !active() || current_clipboard_stamp() != Some(stamp) {
            return Err(stale());
        }
        Ok(content)
    }
}

#[cfg(windows)]
pub(super) fn probe() -> Result<Probe, String> {
    native::probe()
}

#[cfg(not(windows))]
pub(super) fn probe() -> Result<Probe, String> {
    Err("Checked note paste is unavailable on this platform.".into())
}

// Delayed clipboard rendering can block a native call. Bound the number of
// workers and stop waiting at the deadline without committing any result.
#[cfg(windows)]
pub(super) fn read(
    probe: Probe,
    current: Arc<dyn Fn() -> bool + Send + Sync>,
) -> Result<Content, String> {
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        time::Duration,
    };
    static WORKERS: AtomicUsize = AtomicUsize::new(0);
    struct Worker;
    impl Drop for Worker {
        fn drop(&mut self) {
            WORKERS.fetch_sub(1, Ordering::AcqRel);
        }
    }
    if WORKERS
        .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
            (count < 2).then_some(count + 1)
        })
        .is_err()
    {
        return Err("Clipboard readers are busy. Try again shortly.".into());
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = cancelled.clone();
    let (sender, receiver) = mpsc::sync_channel(1);
    let worker = Worker;
    std::thread::Builder::new()
        .name("note-clipboard-paste".into())
        .spawn(move || {
            let _worker = worker;
            let result = native::read(probe, &worker_cancelled, &*current);
            let _ = sender.send(result);
        })
        .map_err(|error| format!("Could not start clipboard reader: {error}"))?;
    match receiver.recv_timeout(Duration::from_millis(750)) {
        Ok(result) => result,
        Err(_) => {
            cancelled.store(true, Ordering::Release);
            Err("The clipboard did not respond in time.".into())
        }
    }
}

#[cfg(not(windows))]
pub(super) fn read(_: Probe, _: Arc<dyn Fn() -> bool + Send + Sync>) -> Result<Content, String> {
    Err("Checked note paste is unavailable on this platform.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_content_is_refused_before_image_or_text() {
        let stamp = ClipboardStamp::from_sequence(7).unwrap();
        assert!(classify(true, true, true, Some(stamp)).is_err());
        assert!(classify(true, false, true, Some(stamp)).is_err());
        assert_eq!(
            classify(false, true, true, Some(stamp)),
            Ok(Probe::Image(stamp))
        );
        assert_eq!(
            classify(false, false, true, Some(stamp)),
            Ok(Probe::Text(stamp))
        );
        assert!(classify(false, true, false, None).is_err());
        assert_eq!(classify(false, false, false, None), Ok(Probe::Empty));
    }

    #[test]
    fn text_decode_preserves_unicode_and_stops_at_the_terminator() {
        let bytes: Vec<u8> = "é🦀\r\n\0ignored"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(decode_text(&bytes).unwrap(), "é🦀\r\n");
        assert!(decode_text(&[1]).is_err());
    }

    #[test]
    fn bounded_decoder_rejects_truncation_and_oversized_dimensions() {
        let cancelled = AtomicBool::new(false);
        let mut dib = vec![0; 44];
        dib[0..4].copy_from_slice(&40_u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1_i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1_i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1_u16.to_le_bytes());
        dib[14..16].copy_from_slice(&24_u16.to_le_bytes());
        dib[40..44].copy_from_slice(&[3, 2, 1, 0]);
        let decoded = decode_clipboard_dib(&dib, 8, &cancelled).unwrap();
        assert_eq!(decoded.image().dimensions(), (1, 1));
        assert_eq!(decoded.image().as_raw(), &[1, 2, 3, 255]);
        assert!(decode_clipboard_dib(&dib[..42], 8, &cancelled).is_err());
        dib[4..8].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(decode_clipboard_dib(&dib, 8, &cancelled).is_err());
    }

    #[test]
    fn bounded_png_preserves_alpha_and_rejects_invalid_or_cancelled_data() {
        let mut png = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut png),
            &[11, 22, 33, 44],
            1,
            1,
            image::ColorType::Rgba8,
        )
        .unwrap();
        let cancelled = AtomicBool::new(false);
        let decoded = decode_clipboard_png(&png, &cancelled).unwrap();
        assert_eq!(decoded.image().dimensions(), (1, 1));
        assert_eq!(decoded.image().as_raw(), &[11, 22, 33, 44]);
        assert!(decode_clipboard_png(&png[..12], &cancelled).is_err());
        let mut oversized = png.clone();
        oversized[16..20].copy_from_slice(&16_777_217_u32.to_be_bytes());
        assert!(decode_clipboard_png(&oversized, &cancelled).is_err());
        cancelled.store(true, std::sync::atomic::Ordering::Release);
        assert!(decode_clipboard_png(&png, &cancelled).is_err());
    }
}
