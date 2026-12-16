//! The drawer reads one private derivative at a time. It never holds an edit or send token.
use super::{BackendChat, BTreeMap, Method, OwnerEvent, QueueRemoveTarget, json};
use gpui::RenderImage;
use pion_native_dev::private_preview::decode_thumbnail;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct QueueThumbnails {
    rows: BTreeMap<usize, Row>,
    pending: Option<PreviewRequest>,
}

struct PreviewRequest {
    ticket: u64,
    source: QueueRemoveTarget,
    row: usize,
    image: usize,
}

struct Row {
    source: QueueRemoveTarget,
    images: Vec<Option<Arc<RenderImage>>>,
    next: usize,
}

impl Row {
    fn current(&self, chat: &BackendChat, index: usize) -> bool {
        chat.current_queue_scope(&self.source) && chat.session_path().is_some_and(|path|
            chat.queue.row_identity(path, &self.source.backend, index)
                == Some((self.source.revision, self.source.run_id.as_str())))
    }
}

impl QueueThumbnails {
    pub(crate) fn images(&self, chat: &BackendChat, index: usize) -> &[Option<Arc<RenderImage>>] {
        self.rows.get(&index).filter(|r| r.current(chat, index)).map_or(&[], |r| &r.images)
    }

    pub(crate) fn poll(&mut self, chat: &BackendChat, open: bool, mut release: impl FnMut(Arc<RenderImage>)) -> bool {
        let sources = chat.session_path().zip(chat.queue_backend())
            .map(|(path, backend)| chat.queue.image_rows(path, backend))
            .filter(|rows| !rows.is_empty() && chat.panel_active()).unwrap_or_default();
        // A new queue revision may just move an unchanged run. Keep its decoded slots by run ID.
        let changed = self.rows.len() != sources.len()
            || self.rows.first_key_value().is_some_and(|(&index, row)| !row.current(chat, index));
        if changed {
            let mut old: BTreeMap<_, _> = std::mem::take(&mut self.rows).into_values()
                .map(|row| (row.source.run_id.clone(), row)).collect();
            for &(index, count) in sources {
                let Some(source) = chat.queue_row_target(index) else { continue; };
                let row = if old.get(&source.run_id).is_some_and(|r|
                    r.images.len() == count && chat.current_queue_scope(&r.source)) {
                    let mut row = old.remove(&source.run_id).unwrap();
                    row.source = source;
                    row
                } else {
                    Row { source, images: vec![None; count], next: 0 }
                };
                self.rows.insert(index, row);
            }
            for image in old.into_values().flat_map(|row| row.images).flatten() { release(image); }
        }
        if open && self.pending.is_none()
            && let Some((&index, row)) = self.rows.iter_mut().find(|(_, row)| row.next < row.images.len())
            && let Ok(ticket) = chat.next_ticket() {
            let mut params = row.source.params();
            params["imageIndex"] = json!(row.next);
            if BackendChat::dispatch(&chat.owner, #[cfg(test)] &chat.history_test_wire,
                Method::QueuePreview, params, ticket).is_ok() {
                self.pending = Some(PreviewRequest { ticket, source: row.source.clone(), row: index, image: row.next });
            } else {
                row.next += 1;
            }
        }
        changed
    }

    pub(crate) fn on_event(&mut self, chat: &BackendChat, event: &OwnerEvent) {
        let Some(request) = &self.pending else { return; };
        let value = match event {
            OwnerEvent::Response(r) if r.connection_epoch == chat.epoch && r.method == Method::QueuePreview
                && r.ticket == request.ticket => r.result.as_ref().ok(),
            OwnerEvent::Rejected { ticket } if *ticket == request.ticket => None,
            OwnerEvent::Closed { epoch } if *epoch == chat.epoch => { self.pending = None; return; }
            _ => return,
        };
        let PreviewRequest { row: index, image, source, .. } = self.pending.take().unwrap();
        let Some(row) = self.rows.get_mut(&index) else { return; };
        if row.next != image || row.source != source || !row.current(chat, index) { return; }
        let params = source.params();
        row.images[image] = value.filter(|v| v["target"] == params["target"] && v["queue"] == params["queue"]
            && v["imageIndex"].as_u64() == Some(image as u64))
            .and_then(|v| decode_thumbnail(&v["thumbnail"]))
            .and_then(crate::media_dialog::render_thumbnail);
        row.next += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{ConversationTarget, Rc, ReadOnlyOwner, RefCell, Response, Selection, history_load_tests::TestWire};

    #[test]
    fn queue_images_follow_runs_and_discard_removed_or_reselected_receipts() {
        let mut chat = BackendChat::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(1))), "/work".into()).unwrap();
        let wire = TestWire::default();
        chat.history_test_wire = Some(wire.clone());
        chat.revision = 1;
        let target = ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) };
        chat.selected = Some(Selection { route: "a".into(), revision: 1, target: target.clone() });
        chat.expected_resume_backend = Some("b".into());
        chat.admission.selected = true;
        let snapshot = |chat: &mut BackendChat, revision: u64, ids: &[&str], counts: &[u64]| {
            let event = json!({"queueScope":{"cwd":"/work","sessionPath":"/sdk/a.jsonl","backendId":"b","revision":revision},
                "steering":[], "followUp":vec!["same"; ids.len()], "nativeFollowUpCount":0,
                "followUpRunIds":ids, "followUpImageCounts":counts});
            assert!(chat.queue.observe_event(&target, Some("b"), false, false, &event));
        };
        let reply = |run: &str, image: u64| {
            let (method, mut params, ticket) = wire.borrow_mut().pop_front().unwrap();
            assert_eq!(method, Method::QueuePreview);
            assert_eq!(params["queue"]["runId"], run);
            assert_eq!(params["imageIndex"], image);
            params["thumbnail"] = json!({"mimeType":"image/png","width":1,"height":1,
                "data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNIOSH3HwAFKAJKziYU3QAAAABJRU5ErkJggg=="});
            OwnerEvent::Response(Response { connection_epoch: 1, ticket, id: ticket, method, result: Ok(params) })
        };
        snapshot(&mut chat, 1, &["first", "second"], &[2, 1]);
        let mut thumbnails = QueueThumbnails::default();
        thumbnails.poll(&chat, false, drop);
        assert!(wire.borrow().is_empty());
        thumbnails.poll(&chat, true, drop);
        thumbnails.poll(&chat, true, drop);
        assert_eq!(wire.borrow().len(), 1);
        assert!(!chat.mutation_pending() && chat.queue_remove_target(0).is_some());
        thumbnails.on_event(&chat, &reply("first", 0));
        let image = thumbnails.images(&chat, 0)[0].clone().unwrap();
        thumbnails.poll(&chat, true, drop);
        thumbnails.on_event(&chat, &reply("first", 1));
        snapshot(&mut chat, 2, &["second", "first"], &[1, 2]);
        thumbnails.poll(&chat, true, |_| panic!("reorder dropped an image"));
        assert!(Arc::ptr_eq(&image, thumbnails.images(&chat, 1)[0].as_ref().unwrap()));
        assert!(thumbnails.images(&chat, 1)[1].is_some());
        snapshot(&mut chat, 3, &["first"], &[2]);
        thumbnails.on_event(&chat, &reply("second", 0));
        thumbnails.poll(&chat, true, drop);
        assert!(Arc::ptr_eq(&image, thumbnails.images(&chat, 0)[0].as_ref().unwrap()));
        assert!(wire.borrow().is_empty());
        snapshot(&mut chat, 4, &["third"], &[1]);
        let mut released = 0;
        thumbnails.poll(&chat, true, |_| released += 1);
        assert_eq!(released, 2);
        chat.revision += 2;
        chat.selected.as_mut().unwrap().revision = chat.revision;
        thumbnails.on_event(&chat, &reply("third", 0));
        thumbnails.poll(&chat, true, drop);
        assert!(thumbnails.images(&chat, 0)[0].is_none());
        let OwnerEvent::Response(r) = reply("third", 0) else { unreachable!() };
        thumbnails.on_event(&chat, &OwnerEvent::Rejected { ticket: r.ticket });
        thumbnails.poll(&chat, true, drop);
        assert!(wire.borrow().is_empty());
    }
}
