//! One frozen history stream on the existing executor and guardian. The UI
//! can receive Context, one complete early rail, and Done. No per-chunk baton.
use super::{HistoryLive, HistoryWorkDone, HistoryWorkMessage, Method, Response, SAFE_INTEGER};
use pion_native_dev::agent_client::{HistoryReadPort, HistoryReadResponse, HistoryWakeNotifier};
use serde_json::Value;
use std::{future::Future, sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc::Sender}};

type Reply = Result<HistoryReadResponse, &'static str>;

pub(super) async fn drive(browser: HistoryLive, response: Response, anchor: Option<String>, root: u64,
    port: HistoryReadPort, retired: Arc<AtomicBool>, wake: Option<HistoryWakeNotifier>, send: Sender<HistoryWorkMessage>) {
    drive_reads(browser, response, anchor, root, &retired, wake, send,
        |params| port.read_page_until_retired(params, retired.clone()),
        |params| port.read_index_until_retired(params, retired.clone())).await;
}

#[cfg(test)]
pub(super) async fn drive_with<F: Future<Output = Reply>>(
    browser: HistoryLive, response: Response, anchor: Option<String>, root: u64, retired: &AtomicBool,
    wake: Option<HistoryWakeNotifier>, send: Sender<HistoryWorkMessage>, read_page: impl FnMut(Value) -> F,
) {
    drive_reads(browser, response, anchor, root, retired, wake, send,
        read_page, |_| std::future::ready(Err("no fixture index"))).await;
}

async fn drive_reads<P: Future<Output = Reply>, I: Future<Output = Reply>>(
    mut browser: HistoryLive, response: Response, anchor: Option<String>, root: u64, retired: &AtomicBool,
    wake: Option<HistoryWakeNotifier>, send: Sender<HistoryWorkMessage>,
    mut read_page: impl FnMut(Value) -> P, mut read_index: impl FnMut(Value) -> I,
) {
    let epoch = response.connection_epoch;
    let mut response = response;
    if let Ok(value) = &mut response.result && value["windowPreview"] == true {
        if let Some(params) = browser.prepare_window_preview(value) {
            if send.send(HistoryWorkMessage::Context(browser.context_publication())).is_err() { return; }
            if let Some(wake) = &wake { wake.notify(); }
            if retired.load(Ordering::Acquire) { return; }
            let next = read_page(params).await;
            if retired.load(Ordering::Acquire) { return; }
            response.result = next.ok().filter(|r| r.connection_epoch == epoch)
                .map_or_else(|| Err("history page unavailable".into()), |r| r.result);
        } else { response.result = Err("invalid window preview".into()); }
    }
    let (mut accepted, mut commit) = browser.receive_work(response, anchor.as_deref());
    if commit.as_ref().is_some_and(|commit| commit.context) {
        if send.send(HistoryWorkMessage::Context(browser.context_publication())).is_err() { return; }
        if let Some(wake) = &wake { wake.notify(); }
        if let Some(mut read) = browser.context_index_read(root) {
            while !retired.load(Ordering::Acquire) {
                // The guardian drains a committed G1 ID even when display is retired.
                let reply = read_index(read.params()).await;
                if retired.load(Ordering::Acquire) { break; }
                let Some(value) = reply.ok().filter(|reply| reply.connection_epoch == epoch)
                    .and_then(|reply| reply.result.ok()) else { break; };
                match read.append(&value) {
                    Ok(Some(index)) => {
                        if retired.load(Ordering::Acquire) { break; }
                        if send.send(HistoryWorkMessage::Index(index)).is_err() { return; }
                        if let Some(wake) = &wake { wake.notify(); }
                        break;
                    }
                    Ok(None) => (),
                    Err(_) => break,
                }
            }
            // A failed optional rail read never mutates the full transfer or retries.
        }
    }
    while !accepted && browser.continuation_root() == Some(root) {
        if retired.load(Ordering::Acquire) {
            drop(browser.interrupt_read());
            commit = None;
            break;
        }
        let next = browser.transport_ticket().checked_add(1).filter(|ticket| *ticket <= SAFE_INTEGER);
        let request = next.ok_or("history ticket space exhausted").and_then(|ticket| browser.load_continuation(ticket));
        let request = match request {
            Ok(request) => request,
            Err(error) => { drop(browser.fail_continuation(root, error)); commit = None; break; }
        };
        // This await retains the real request after UI cancellation, while
        // returning the executor thread to its pool until the original reply.
        let reply = read_page(request.params).await;
        if retired.load(Ordering::Acquire) {
            drop(browser.interrupt_read());
            commit = None;
            break;
        }
        let Some(reply) = reply.ok().filter(|reply| reply.connection_epoch == epoch) else {
            // This is a local projection failure, without a matching G1
            // receipt. Only the guardian may settle a committed wire slot.
            browser.fail_work(request.ticket);
            drop(browser.abandon_read());
            // A prepared Context was already sent. Preserve the front's
            // publication (including later live data) when Done is adopted.
            if commit.take().is_some_and(|commit| commit.context) {
                browser = browser.take_response_work();
            }
            break;
        };
        (accepted, commit) = browser.receive_work(Response { connection_epoch: epoch, id: reply.id,
            ticket: request.ticket, method: Method::HistoryPage, result: reply.result }, anchor.as_deref());
    }
    let _ = send.send(HistoryWorkMessage::Done(HistoryWorkDone { browser, accepted, commit }));
    if let Some(wake) = wake { wake.notify(); }
}
