//! The raster worker of an editor view: the engine ([`RasterWorkerEngine`]) that draws the raster
//! requests of the viewport's raster lane, and the way that the requests reach it and its
//! responses come back.
//!
//! - On the desktop, GPUI's background executor runs the requests one at a time, in their order,
//!   on a thread of its pool.
//! - In the browser, a Web Worker that the view starts runs them: it loads the editor's own
//!   WebAssembly module, which the page has fetched and compiled already, with the module's
//!   [`RasterWorkerHost`], and takes each request as bytes and answers with the bytes of its
//!   response and its pixels apart, whose buffer it hands over without a copy. It needs no
//!   cross-origin isolation of the page. Where the browser starts no Web Worker, or the Web Worker
//!   fails, GPUI's background executor runs the requests, which in the browser is the UI thread.

use std::collections::VecDeque;

use f_office_raster::{RasterRequest, RasterResponse, RasterWorkerEngine};

use crate::perf::{DrawPlace, RasterStart};

#[cfg(target_family = "wasm")]
pub mod web;

/// What the browser's raster worker tells the view.
#[derive(Debug)]
pub enum Reply {
    /// The worker answered a request, and the UI thread took `take_ms` milliseconds to read the
    /// answer.
    Answer {
        /// The response.
        response: RasterResponse,
        /// How long reading it took, in milliseconds.
        take_ms: f64,
    },
    /// The worker started.
    Started(RasterStart),
    /// The worker stopped, for the reason given: the requests that it did not answer get no
    /// answer.
    Stopped(String),
}

/// The raster worker of an editor view.
pub enum RasterWorker {
    /// GPUI's background executor runs the requests with this engine, one at a time: on a thread
    /// of the desktop's pool, or on the UI thread in the browser.
    Executor {
        /// The engine, while no request holds it, boxed so that it moves to the executor's
        /// thread and back as a pointer.
        engine: Option<Box<RasterWorkerEngine>>,
        /// The requests that wait for the engine, in their order.
        queue: VecDeque<RasterRequest>,
    },
    /// The browser's Web Worker.
    #[cfg(target_family = "wasm")]
    Web(web::WebRasterWorker),
}

impl RasterWorker {
    /// The worker of GPUI's background executor.
    #[must_use]
    pub fn executor() -> Self {
        Self::Executor {
            engine: Some(Box::new(RasterWorkerEngine::new())),
            queue: VecDeque::new(),
        }
    }

    /// Where the worker draws.
    #[must_use]
    pub const fn place(&self) -> DrawPlace {
        match self {
            Self::Executor { .. } if cfg!(target_family = "wasm") => DrawPlace::UiThread,
            Self::Executor { .. } => DrawPlace::Thread,
            #[cfg(target_family = "wasm")]
            Self::Web(_) => DrawPlace::WebWorker,
        }
    }

    /// Gives the worker `request`.
    ///
    /// # Errors
    ///
    /// The worker stopped, for the reason given.
    pub fn send(&mut self, request: RasterRequest) -> Result<(), String> {
        match self {
            Self::Executor { queue, .. } => {
                queue.push_back(request);
                Ok(())
            }
            #[cfg(target_family = "wasm")]
            Self::Web(worker) => worker.send(&request),
        }
    }

    /// The next request of GPUI's background executor with the engine to draw it, when the
    /// engine is free and a request waits; the caller gives the engine back with
    /// [`RasterWorker::give_back`].
    pub fn next_run(&mut self) -> Option<(Box<RasterWorkerEngine>, RasterRequest)> {
        match self {
            Self::Executor { engine, queue } if engine.is_some() => {
                let request = queue.pop_front()?;
                Some((engine.take()?, request))
            }
            Self::Executor { .. } => None,
            #[cfg(target_family = "wasm")]
            Self::Web(_) => None,
        }
    }

    /// Takes back the engine of GPUI's background executor after a request.
    pub fn give_back(&mut self, returned: Box<RasterWorkerEngine>) {
        match self {
            Self::Executor { engine, .. } => *engine = Some(returned),
            #[cfg(target_family = "wasm")]
            Self::Web(_) => {}
        }
    }
}
