//! The browser's raster worker: a Web Worker that runs the editor's own WebAssembly module.
//!
//! The view makes the Web Worker from a short script in a `blob:` address, as a module worker,
//! and sends it the address of the module's JavaScript glue and the compiled module, which the
//! browser then needs neither to fetch nor to compile again. The Web Worker imports the glue,
//! makes the module's [`RasterWorkerHost`] and answers each request with the bytes of the
//! response and its pixels apart, whose buffers it hands over without a copy. It holds the
//! requests that come before it has started. The page needs no cross-origin isolation, and the
//! bundle no file more than the module and its glue.

use f_office_raster::{RasterRequest, RasterResponse, RasterWorkerEngine};
use futures::channel::mpsc::UnboundedSender;
use js_sys::{Array, Object, Reflect, Uint8Array};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{
    Blob, BlobPropertyBag, ErrorEvent, MessageEvent, Url, Worker, WorkerOptions, WorkerType,
};
use web_time::Instant;

use super::Reply;
use crate::perf::RasterStart;

/// The script of the Web Worker: it starts the module from the glue's address and the compiled
/// module of the first message, says how long that took, holds the requests that come before it
/// started, and answers each request with the bytes of the response and its pixels.
const WORKER_SCRIPT: &str = r#"let host = null;
const held = [];
function answer(message) {
  try {
    const [header, pixels] = host.execute(message.bytes);
    self.postMessage({ kind: "response", header, pixels }, [header.buffer, pixels.buffer]);
  } catch (error) {
    self.postMessage({ kind: "failed", error: String(error) });
  }
}
async function start(message) {
  try {
    const begun = performance.now();
    const glue = await import(message.url);
    await glue.default({ module_or_path: message.module });
    host = new glue.RasterWorkerHost();
    self.postMessage({ kind: "ready", loadMs: performance.now() - begun });
    for (const message of held.splice(0)) answer(message);
  } catch (error) {
    self.postMessage({ kind: "failed", error: String(error) });
  }
}
self.onmessage = (event) => {
  const message = event.data;
  if (message.kind === "start") start(message);
  else if (host === null) held.push(message);
  else answer(message);
};
"#;

#[wasm_bindgen]
extern "C" {
    /// The address of the module's JavaScript glue, which the Web Worker imports.
    #[wasm_bindgen(thread_local_v2, js_namespace = ["import", "meta"], js_name = url)]
    static GLUE_URL: String;
}

/// The Web Worker of an editor view, which stops when the view drops it.
pub struct WebRasterWorker {
    worker: Worker,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(ErrorEvent)>,
}

impl WebRasterWorker {
    /// Starts the Web Worker, which tells `replies` when it started, each answer, and when it
    /// stopped.
    ///
    /// # Errors
    ///
    /// The browser started no Web Worker, as when the page's content security policy allows no
    /// worker of a `blob:` address.
    pub fn start(replies: UnboundedSender<Reply>) -> Result<Self, JsValue> {
        let parts = Array::of1(&JsValue::from_str(WORKER_SCRIPT));
        let kind = BlobPropertyBag::new();
        kind.set_type("text/javascript");
        let blob = Blob::new_with_str_sequence_and_options(&parts, &kind)?;
        let address = Url::create_object_url_with_blob(&blob)?;
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker = Worker::new_with_options(&address, &options).inspect_err(|_| {
            let _ = Url::revoke_object_url(&address);
        })?;
        let made = Instant::now();
        let answers = replies.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let reply = reply_of(&event.data(), made);
            if !matches!(reply, Reply::Answer { .. }) {
                let _ = Url::revoke_object_url(&address);
            }
            let _ = answers.unbounded_send(reply);
        });
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        let on_error = Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
            event.prevent_default();
            let why = format!("the raster Web Worker failed: {}", event.message());
            let _ = replies.unbounded_send(Reply::Stopped(why));
        });
        worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        let first = Object::new();
        Reflect::set(&first, &"kind".into(), &"start".into())?;
        Reflect::set(&first, &"url".into(), &GLUE_URL.with(|url| url.into()))?;
        Reflect::set(&first, &"module".into(), &wasm_bindgen::module())?;
        worker.post_message(&first)?;
        Ok(Self {
            worker,
            _on_message: on_message,
            _on_error: on_error,
        })
    }

    /// Sends `request` to the Web Worker as bytes, whose buffer it hands over.
    ///
    /// # Errors
    ///
    /// The request has no byte form, or the Web Worker takes no message.
    pub fn send(&self, request: &RasterRequest) -> Result<(), String> {
        let bytes = request
            .to_bytes()
            .map_err(|error| format!("a raster request has no byte form: {error}"))?;
        let bytes = Uint8Array::from(bytes.as_slice());
        let message = Object::new();
        let _ = Reflect::set(&message, &"kind".into(), &"request".into());
        let _ = Reflect::set(&message, &"bytes".into(), &bytes);
        self.worker
            .post_message_with_transfer(&message, &Array::of1(&bytes.buffer()))
            .map_err(|error| format!("the raster Web Worker takes no request: {error:?}"))
    }
}

impl Drop for WebRasterWorker {
    fn drop(&mut self) {
        self.worker.terminate();
    }
}

/// What the Web Worker's message `data` tells, for a worker made at `made`.
fn reply_of(data: &JsValue, made: Instant) -> Reply {
    let reading = Instant::now();
    let kind = field(data, "kind").and_then(|kind| kind.as_string());
    match kind.as_deref() {
        Some("response") => match response_of(data) {
            Ok(response) => Reply::Answer {
                response,
                take_ms: milliseconds_since(reading),
            },
            Err(why) => Reply::Stopped(why),
        },
        Some("ready") => Reply::Started(RasterStart {
            ms: milliseconds_since(made),
            load_ms: field(data, "loadMs")
                .and_then(|load| load.as_f64())
                .unwrap_or_default(),
        }),
        _ => {
            let error = field(data, "error").and_then(|error| error.as_string());
            Reply::Stopped(format!(
                "the raster Web Worker stopped: {}",
                error.unwrap_or_default()
            ))
        }
    }
}

/// The response in the Web Worker's message `data`.
fn response_of(data: &JsValue) -> Result<RasterResponse, String> {
    let header = bytes_of(data, "header")?;
    let pixels = bytes_of(data, "pixels")?;
    RasterResponse::from_bytes(&header, pixels)
        .map_err(|error| format!("the raster Web Worker's answer does not read: {error}"))
}

/// The bytes of the field `name` of `data`.
fn bytes_of(data: &JsValue, name: &str) -> Result<Vec<u8>, String> {
    field(data, name)
        .and_then(|bytes| bytes.dyn_into::<Uint8Array>().ok())
        .map(|bytes| bytes.to_vec())
        .ok_or_else(|| format!("the raster Web Worker's answer has no {name}"))
}

/// The field `name` of `data`.
fn field(data: &JsValue, name: &str) -> Option<JsValue> {
    Reflect::get(data, &name.into()).ok()
}

/// The milliseconds since `start`.
fn milliseconds_since(start: Instant) -> f64 {
    Instant::now().duration_since(start).as_secs_f64() * 1000.0
}

/// The raster worker's side of the Web Worker: the engine that draws the requests that come as
/// bytes, which the Web Worker's script makes after it started the module.
#[wasm_bindgen]
pub struct RasterWorkerHost {
    engine: RasterWorkerEngine,
    start: Instant,
}

impl Default for RasterWorkerHost {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl RasterWorkerHost {
    /// A host with an engine that holds no file yet.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        console_error_panic_hook::set_once();
        Self {
            engine: RasterWorkerEngine::new(),
            start: Instant::now(),
        }
    }

    /// Draws the request of `request`, its bytes, and gives the bytes of the response and the
    /// pixels of its drawing, none when it failed.
    ///
    /// # Errors
    ///
    /// The bytes are not a request, or the response has no byte form.
    pub fn execute(&mut self, request: &[u8]) -> Result<Array, JsValue> {
        let request = RasterRequest::from_bytes(request)
            .map_err(|error| JsValue::from_str(&format!("not a raster request: {error}")))?;
        let start = self.start;
        let response = self
            .engine
            .execute(request, &move || Instant::now().duration_since(start));
        let header = response.to_bytes().map_err(|error| {
            JsValue::from_str(&format!("the response has no byte form: {error}"))
        })?;
        let pixels = response
            .drawing
            .map(|drawn| drawn.value.into_data())
            .unwrap_or_default();
        Ok(Array::of2(
            &Uint8Array::from(header.as_slice()),
            &Uint8Array::from(pixels.as_slice()),
        ))
    }
}
