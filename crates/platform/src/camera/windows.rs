//! Windows: Media Foundation. The first video capture device is opened as a
//! media source, and a source reader with video processing on turns its
//! pictures into RGB32 (B, G, R, X) on a thread of its own, which keeps the
//! newest one. Windows' camera privacy switch refuses with
//! `E_ACCESSDENIED`, which is the camera's `Denied`.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFActivate, IMFAttributes, IMFMediaSource, IMFSample, IMFSourceReader,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR,
    MF_VERSION, MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromMediaSource,
    MFEnumDeviceSources, MFMediaType_Video, MFSTARTUP_FULL, MFShutdown, MFStartup,
    MFVideoFormat_RGB32,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::core::{Interface, Result};

use super::{Camera, Frame, State};

struct Shared {
    frame: Option<Frame>,
    state: State,
}

pub struct WinCamera {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
}

pub fn open(width: u32, height: u32) -> std::result::Result<WinCamera, String> {
    let shared = Arc::new(Mutex::new(Shared {
        frame: None,
        state: State::Starting,
    }));
    let stop = Arc::new(AtomicBool::new(false));
    let (slot, stopped) = (shared.clone(), stop.clone());
    std::thread::Builder::new()
        .name("camera".into())
        .spawn(move || {
            let end = unsafe { run(&slot, &stopped, width, height) };
            let mut shared = slot.lock().unwrap();
            match end {
                Ok(None) => {}
                Ok(Some(state)) => shared.state = state,
                Err(e) if e.code() == E_ACCESSDENIED => shared.state = State::Denied,
                Err(e) => {
                    log::warn!("the camera stopped: {e}");
                    shared.state = State::Failed;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(WinCamera { shared, stop })
}

/// The first video capture device as a media source; `None` when there is
/// none.
unsafe fn first_camera() -> Result<Option<IMFMediaSource>> {
    unsafe {
        let mut attributes: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
        attributes.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        let mut devices: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFEnumDeviceSources(&attributes, &mut devices, &mut count)?;
        if devices.is_null() {
            return Ok(None);
        }
        let list = std::slice::from_raw_parts_mut(devices, count as usize);
        let first = list.first().cloned().flatten();
        // Release every activation object, then the array itself.
        for device in list.iter_mut() {
            drop(device.take());
        }
        CoTaskMemFree(Some(devices as *const _));
        match first {
            Some(device) => Ok(Some(device.ActivateObject::<IMFMediaSource>()?)),
            None => Ok(None),
        }
    }
}

/// Read pictures until `stop`; the state to end in, if not a failure.
unsafe fn run(
    shared: &Mutex<Shared>,
    stop: &AtomicBool,
    width: u32,
    height: u32,
) -> Result<Option<State>> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let ended = (|| {
            let Some(source) = first_camera()? else {
                return Ok(Some(State::NoCamera));
            };
            let read = (|| {
                let mut attributes: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attributes, 1)?;
                let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
                attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
                let reader = MFCreateSourceReaderFromMediaSource(&source, &attributes)?;
                let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
                let wanted = MFCreateMediaType()?;
                wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
                reader.SetCurrentMediaType(stream, None, &wanted)?;
                let size = reader
                    .GetCurrentMediaType(stream)?
                    .GetUINT64(&MF_MT_FRAME_SIZE)?;
                let (w, h) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
                pictures(&reader, stream, (w, h), (width, height), shared, stop)
            })();
            let _ = source.Shutdown();
            read
        })();
        let _ = MFShutdown();
        CoUninitialize();
        ended
    }
}

unsafe fn pictures(
    reader: &IMFSourceReader,
    stream: u32,
    (w, h): (usize, usize),
    (max_w, max_h): (u32, u32),
    shared: &Mutex<Shared>,
    stop: &AtomicBool,
) -> Result<Option<State>> {
    let mut serial = 0u64;
    while !stop.load(Ordering::Relaxed) {
        let mut flags = 0u32;
        let mut sample: Option<IMFSample> = None;
        unsafe {
            reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))?;
        }
        if flags & (MF_SOURCE_READERF_ERROR.0 as u32 | MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0
        {
            return Ok(Some(State::Failed));
        }
        let Some(sample) = sample else { continue };
        let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
        let Ok(buffer) = buffer.cast::<IMF2DBuffer>() else {
            continue;
        };
        let (mut first, mut pitch) = (std::ptr::null_mut::<u8>(), 0i32);
        unsafe { buffer.Lock2D(&mut first, &mut pitch)? };
        // `first` is the top row; a bottom-up picture has a negative pitch.
        // Copy it into rows that go down, then fit it in the box.
        let row = w * 4;
        let mut rows = Vec::with_capacity(row * h);
        if !first.is_null() && pitch.unsigned_abs() as usize >= row {
            for y in 0..h {
                let at = unsafe { first.offset(y as isize * pitch as isize) };
                rows.extend_from_slice(unsafe { std::slice::from_raw_parts(at, row) });
            }
        }
        unsafe {
            let _ = buffer.Unlock2D();
        }
        if let Some((fw, fh, bgra)) = super::fit(&rows, w, h, row, max_w, max_h) {
            serial += 1;
            let mut shared = shared.lock().unwrap();
            shared.frame = Some(Frame {
                width: fw,
                height: fh,
                bgra,
                serial,
            });
            shared.state = State::Running;
        }
    }
    Ok(None)
}

impl Camera for WinCamera {
    fn state(&self) -> State {
        self.shared.lock().unwrap().state
    }

    fn frame(&self, after: u64) -> Option<Frame> {
        let shared = self.shared.lock().unwrap();
        shared.frame.as_ref().filter(|f| f.serial > after).cloned()
    }
}

impl Drop for WinCamera {
    fn drop(&mut self) {
        // The thread sees it after the picture it waits for, and turns the
        // camera off.
        self.stop.store(true, Ordering::Relaxed);
    }
}
