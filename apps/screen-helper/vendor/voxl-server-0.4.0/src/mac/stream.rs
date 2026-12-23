//! ScreenCaptureKit streams: one display or one independent window, with a Rust callback
//! for every sample buffer (video frames for capture, system audio for the audio module).

use super::ffi::CMSampleBufferRef;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_core_media::CMSampleBuffer;
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCShareableContent, SCStream, SCStreamConfiguration,
    SCStreamDelegate, SCStreamOutput, SCStreamOutputType,
};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

pub use objc2_screen_capture_kit::SCStreamOutputType as OutputType;

type Handler = Box<dyn Fn(CMSampleBufferRef, SCStreamOutputType) + Send + Sync>;

pub struct Ivars {
    handler: Handler,
    stopped: Arc<AtomicBool>,
    stop_error_code: Arc<AtomicIsize>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Output doesn't implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "VoxlStreamOutput"]
    #[ivars = Ivars]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(&self, _stream: &SCStream, sample: &CMSampleBuffer, ty: SCStreamOutputType) {
            (self.ivars().handler)(sample as *const CMSampleBuffer as CMSampleBufferRef, ty);
        }
    }

    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn did_stop(&self, _stream: &SCStream, error: &NSError) {
            let code = error.code();
            log::warn!(
                "screen capture stopped (code {code}): {}",
                error.localizedDescription()
            );
            self.ivars().stop_error_code.store(code, Ordering::Relaxed);
            self.ivars().stopped.store(true, Ordering::Relaxed);
            crate::wake_hub();
        }
    }
);

impl Output {
    fn new(
        handler: Handler,
        stopped: Arc<AtomicBool>,
        stop_error_code: Arc<AtomicIsize>,
    ) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars {
            handler,
            stopped,
            stop_error_code,
        });
        unsafe { msg_send![super(this), init] }
    }
}

/// Objective-C objects handed between threads: ScreenCaptureKit objects may be used
/// from any thread.
struct SendBox<T>(T);
unsafe impl<T> Send for SendBox<T> {}

/// A running capture; stops when dropped.
pub struct Stream {
    stream: SendBox<Retained<SCStream>>,
    _output: SendBox<Retained<Output>>,
    _queue: SendBox<dispatch2::DispatchRetained<DispatchQueue>>,
    /// Set when ScreenCaptureKit ends the stream (display/window gone, permission revoked).
    pub stopped: Arc<AtomicBool>,
    /// `NSError.code` recorded when `didStopWithError:` fired (0 if not stopped by error).
    pub stop_error_code: Arc<AtomicIsize>,
}

fn shareable_display(id: u32) -> Result<Retained<SCDisplay>, String> {
    // The lid can close during startup or an existing stream. Let the display
    // wake and retry the same ID only. Never silently share another monitor.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let retry_until = std::time::Instant::now() + Duration::from_secs(4);
    loop {
        match lookup_display(
            id,
            deadline.saturating_duration_since(std::time::Instant::now()),
        )? {
            Some(display) => return Ok(display),
            None if std::time::Instant::now() + Duration::from_millis(300) < retry_until => {
                std::thread::sleep(Duration::from_millis(250));
            }
            None if unsafe { super::ffi::CGDisplayIsAsleep(id) } != 0 => {
                return Err(format!("capture display {id} is asleep"));
            }
            None => return Err(format!("display {id} is not available for capture")),
        }
    }
}

fn lookup_display(id: u32, timeout: Duration) -> Result<Option<Retained<SCDisplay>>, String> {
    let (tx, rx) = mpsc::channel::<Result<Option<SendBox<Retained<SCDisplay>>>, String>>();
    let block = block2::RcBlock::new(move |content: *mut SCShareableContent, err: *mut NSError| {
        let r = match unsafe { Retained::retain(content) } {
            Some(c) => Ok(unsafe { c.displays() }
                .iter()
                .find(|d| unsafe { d.displayID() } == id)
                .map(SendBox)),
            None => Err(unsafe { err.as_ref() }
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "no shareable content".into())),
        };
        let _ = tx.send(r);
    });
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&block) };
    match rx.recv_timeout(timeout) {
        Ok(r) => r.map(|display| display.map(|b| b.0)),
        Err(_) => Err("timed out listing displays".into()),
    }
}

/// Starts capturing `display` with the outputs in `types`; `configure` sets up the
/// stream configuration and `handler` gets every sample buffer, on a capture queue.
pub fn start(
    display: u32,
    name: &str,
    types: &[SCStreamOutputType],
    configure: impl FnOnce(&SCStreamConfiguration),
    handler: impl Fn(CMSampleBufferRef, SCStreamOutputType) + Send + Sync + 'static,
) -> Result<Stream, String> {
    let d = shareable_display(display)?;
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            &d,
            &NSArray::new(),
        )
    };
    start_with_filter(&filter, name, types, configure, handler)
}

/// Starts capturing an already constructed `SCContentFilter` (display or desktop-independent
/// single window).
pub fn start_with_filter(
    filter: &SCContentFilter,
    name: &str,
    types: &[SCStreamOutputType],
    configure: impl FnOnce(&SCStreamConfiguration),
    handler: impl Fn(CMSampleBufferRef, SCStreamOutputType) + Send + Sync + 'static,
) -> Result<Stream, String> {
    let stopped = Arc::new(AtomicBool::new(false));
    let stop_error_code = Arc::new(AtomicIsize::new(0));
    let output = Output::new(Box::new(handler), stopped.clone(), stop_error_code.clone());
    let queue = DispatchQueue::new(&format!("voxl.{name}"), None);
    let stream = unsafe {
        let cfg = SCStreamConfiguration::new();
        configure(&cfg);
        let stream = SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            filter,
            &cfg,
            Some(ProtocolObject::from_ref(&*output)),
        );
        for &ty in types {
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*output),
                    ty,
                    Some(&queue),
                )
                .map_err(|e| format!("adding a stream output: {}", e.localizedDescription()))?;
        }
        stream
    };
    let (tx, rx) = mpsc::channel::<Option<String>>();
    let done = block2::RcBlock::new(move |err: *mut NSError| {
        let _ = tx.send(unsafe { err.as_ref() }.map(|e| e.localizedDescription().to_string()));
    });
    unsafe { stream.startCaptureWithCompletionHandler(Some(&done)) };
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(None) => {}
        Ok(Some(e)) => return Err(format!("starting capture: {e}")),
        Err(_) => return Err("timed out starting capture".into()),
    }
    Ok(Stream {
        stream: SendBox(stream),
        _output: SendBox(output),
        _queue: SendBox(queue),
        stopped,
        stop_error_code,
    })
}

impl Drop for Stream {
    fn drop(&mut self) {
        // Wait for the stop, so a stream started right after (new size) doesn't overlap.
        let (tx, rx) = mpsc::channel::<()>();
        let done = block2::RcBlock::new(move |_err: *mut NSError| {
            let _ = tx.send(());
        });
        unsafe { self.stream.0.stopCaptureWithCompletionHandler(Some(&done)) };
        let _ = rx.recv_timeout(Duration::from_secs(2));
    }
}
