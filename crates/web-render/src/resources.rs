//! Resources the page asks for, fetched by the engine around it.
//!
//! Blitz asks its `NetProvider` for every stylesheet, font and picture. This
//! one only queues the request: the engine takes the queue, fetches each
//! with its own client (cookies, `Referer`, honest `User-Agent`), and gives
//! the answer back. Nothing here touches the network.

use std::collections::HashMap;
use std::sync::Mutex;

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};

/// Names one request until it is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResourceId(pub u64);

/// A resource the page wants. Blitz only ever asks with `GET` and no body.
#[derive(Clone, Debug)]
pub struct ResourceRequest {
    pub id: ResourceId,
    pub url: String,
    pub method: String,
    /// Headers Blitz set itself (usually none); the engine adds its own.
    pub headers: Vec<(String, String)>,
}

/// A successful answer.
#[derive(Clone, Debug)]
pub struct ResourceResponse {
    /// The URL after redirects.
    pub url: String,
    /// The `Content-Type` header, if any.
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

struct Waiting {
    request: Request,
    handler: Box<dyn NetHandler>,
}

#[derive(Default)]
struct Queue {
    next: u64,
    new: Vec<ResourceId>,
    waiting: HashMap<ResourceId, Waiting>,
}

/// The `NetProvider` the document is given.
#[derive(Default)]
pub(crate) struct ResourceQueue {
    queue: Mutex<Queue>,
}

impl NetProvider for ResourceQueue {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.next += 1;
        let id = ResourceId(queue.next);
        queue.new.push(id);
        queue.waiting.insert(id, Waiting { request, handler });
    }
}

impl ResourceQueue {
    pub(crate) fn take_requests(&self) -> Vec<ResourceRequest> {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let new = std::mem::take(&mut queue.new);
        new.into_iter()
            .filter_map(|id| {
                let waiting = queue.waiting.get(&id)?;
                let request = &waiting.request;
                Some(ResourceRequest {
                    id,
                    url: request.url.to_string(),
                    method: request.method.to_string(),
                    headers: request
                        .headers
                        .iter()
                        .filter_map(|(name, value)| {
                            Some((name.to_string(), value.to_str().ok()?.to_owned()))
                        })
                        .collect(),
                })
            })
            .collect()
    }

    /// The URL a waiting request asked for.
    pub(crate) fn url(&self, id: ResourceId) -> Option<String> {
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.waiting.get(&id).map(|w| w.request.url.to_string())
    }

    /// Answers a request. False if `id` was not waiting.
    pub(crate) fn finish(&self, id: ResourceId, result: Result<ResourceResponse, String>) -> bool {
        let waiting = {
            let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            queue.new.retain(|new| *new != id);
            queue.waiting.remove(&id)
        };
        let Some(waiting) = waiting else {
            return false;
        };
        match result {
            Ok(response) => waiting
                .handler
                .bytes(response.url, Bytes::from(response.body)),
            Err(error) => waiting
                .handler
                .error(waiting.request.url.to_string(), error),
        }
        true
    }

    pub(crate) fn waiting(&self) -> usize {
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.waiting.len()
    }
}
