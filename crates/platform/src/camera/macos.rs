//! macOS: AVFoundation. A capture session with the default video device as
//! its input and a video data output in BGRA, whose delegate keeps the
//! newest picture. Everything that may wait (asking the person for the
//! camera, starting and stopping the session) runs on a serial queue of its
//! own, never the interface thread. The bundle's `NSCameraUsageDescription`
//! (packaging/macos/Info.plist) is what the system's prompt shows.
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput,
    AVCaptureOutput, AVCaptureSession, AVCaptureSessionPreset640x480, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaTypeVideo,
};
use objc2_core_foundation::CFString;
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};

use super::{Camera, Frame, State};

struct Shared {
    frame: Option<Frame>,
    state: State,
    serial: u64,
    /// Turned off before the session started: it is not started.
    stopped: bool,
}

struct Ivars {
    shared: Arc<Mutex<Shared>>,
    max: (u32, u32),
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `Pictures`
    // does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "IRCordCameraPictures"]
    #[ivars = Ivars]
    struct Pictures;

    unsafe impl NSObjectProtocol for Pictures {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Pictures {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn picture(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            let (max_w, max_h) = self.ivars().max;
            let Some(fitted) = (unsafe { copy(sample, max_w, max_h) }) else {
                return;
            };
            let mut shared = self.ivars().shared.lock().unwrap();
            shared.serial += 1;
            let (width, height, bgra) = fitted;
            shared.frame = Some(Frame {
                width,
                height,
                bgra,
                serial: shared.serial,
            });
            shared.state = State::Running;
        }
    }
);

impl Pictures {
    fn new(shared: Arc<Mutex<Shared>>, max: (u32, u32)) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars { shared, max });
        unsafe { msg_send![super(this), init] }
    }
}

/// The sample's picture, fitted in the box.
unsafe fn copy(sample: &CMSampleBuffer, max_w: u32, max_h: u32) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let buffer = sample.image_buffer()?;
        CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly);
        let (w, h) = (
            CVPixelBufferGetWidth(&buffer),
            CVPixelBufferGetHeight(&buffer),
        );
        let stride = CVPixelBufferGetBytesPerRow(&buffer);
        let base = CVPixelBufferGetBaseAddress(&buffer) as *const u8;
        let fitted = (!base.is_null() && h > 0).then(|| {
            let pixels = std::slice::from_raw_parts(base, stride * (h - 1) + w * 4);
            super::fit(pixels, w, h, stride, max_w, max_h)
        });
        CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly);
        fitted.flatten()
    }
}

/// The running session and what it needs kept alive.
struct Running {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureVideoDataOutput>,
    _delegate: Retained<Pictures>,
    _queue: DispatchRetained<DispatchQueue>,
}
// AVCaptureSession may be started and stopped from any thread (Apple asks
// for a queue other than the main one); this one is touched only on the
// camera's serial queue and in `Drop`.
unsafe impl Send for Running {}

pub struct MacCamera {
    shared: Arc<Mutex<Shared>>,
    running: Arc<Mutex<Option<Running>>>,
    queue: DispatchRetained<DispatchQueue>,
}

fn key(k: &CFString) -> &NSString {
    // CFString and NSString are toll-free bridged.
    unsafe { &*(k as *const CFString as *const NSString) }
}

/// Build and start the session; the state to show when it cannot.
/// Pictures arrive on a queue of their own, so that stopping the session on
/// the camera's queue never waits on itself.
fn start(shared: &Arc<Mutex<Shared>>, max: (u32, u32)) -> Result<Running, State> {
    let queue = DispatchQueue::new("com.ircord.gpui.camera.pictures", None);
    unsafe {
        let video = AVMediaTypeVideo.ok_or(State::Failed)?;
        let device = AVCaptureDevice::defaultDeviceWithMediaType(video).ok_or(State::NoCamera)?;
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device).map_err(|e| {
            log::warn!("the camera did not open: {e:?}");
            State::Failed
        })?;
        let session = AVCaptureSession::new();
        session.beginConfiguration();
        if session.canSetSessionPreset(AVCaptureSessionPreset640x480) {
            session.setSessionPreset(AVCaptureSessionPreset640x480);
        }
        if !session.canAddInput(&input) {
            return Err(State::Failed);
        }
        session.addInput(&input);
        let output = AVCaptureVideoDataOutput::new();
        let settings: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(
            &[key(kCVPixelBufferPixelFormatTypeKey)],
            &[&*NSNumber::new_u32(kCVPixelFormatType_32BGRA) as &AnyObject],
        );
        output.setVideoSettings(Some(&settings));
        output.setAlwaysDiscardsLateVideoFrames(true);
        let delegate = Pictures::new(shared.clone(), max);
        output.setSampleBufferDelegate_queue(
            Some(ProtocolObject::from_ref(&*delegate)),
            Some(&queue),
        );
        if !session.canAddOutput(&output) {
            return Err(State::Failed);
        }
        session.addOutput(&output);
        session.commitConfiguration();
        session.startRunning();
        Ok(Running {
            session,
            output,
            _delegate: delegate,
            _queue: queue,
        })
    }
}

/// On the queue: start unless turned off meanwhile.
fn start_on(shared: &Arc<Mutex<Shared>>, running: &Arc<Mutex<Option<Running>>>, max: (u32, u32)) {
    if shared.lock().unwrap().stopped {
        return;
    }
    match start(shared, max) {
        Ok(session) => *running.lock().unwrap() = Some(session),
        Err(state) => shared.lock().unwrap().state = state,
    }
}

pub fn open(width: u32, height: u32) -> Result<MacCamera, String> {
    let shared = Arc::new(Mutex::new(Shared {
        frame: None,
        state: State::Starting,
        serial: 0,
        stopped: false,
    }));
    let running = Arc::new(Mutex::new(None));
    let queue = DispatchQueue::new("com.ircord.gpui.camera", None);
    let max = (width, height);
    let video = unsafe { AVMediaTypeVideo }.ok_or("no video media type")?;
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) } {
        AVAuthorizationStatus::Authorized => {
            let (s, r) = (shared.clone(), running.clone());
            queue.exec_async(move || start_on(&s, &r, max));
        }
        AVAuthorizationStatus::NotDetermined => {
            // The system asks the person; the answer comes on a queue of
            // its choosing.
            let (s, r, q) = (shared.clone(), running.clone(), queue.clone());
            let answer = RcBlock::new(move |granted: Bool| {
                if granted.as_bool() {
                    let (s, r) = (s.clone(), r.clone());
                    q.exec_async(move || start_on(&s, &r, max));
                } else {
                    s.lock().unwrap().state = State::Denied;
                }
            });
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &answer) };
        }
        _ => shared.lock().unwrap().state = State::Denied,
    }
    Ok(MacCamera {
        shared,
        running,
        queue,
    })
}

impl Camera for MacCamera {
    fn state(&self) -> State {
        self.shared.lock().unwrap().state
    }

    fn frame(&self, after: u64) -> Option<Frame> {
        let shared = self.shared.lock().unwrap();
        shared.frame.as_ref().filter(|f| f.serial > after).cloned()
    }
}

impl Drop for MacCamera {
    fn drop(&mut self) {
        self.shared.lock().unwrap().stopped = true;
        // Stopping waits for the camera: on the queue, after any start.
        let running = self.running.clone();
        self.queue.exec_async(move || {
            if let Some(running) = running.lock().unwrap().take() {
                // No picture reaches the delegate once it is let go.
                unsafe {
                    running.output.setSampleBufferDelegate_queue(None, None);
                    running.session.stopRunning();
                }
            }
        });
    }
}
