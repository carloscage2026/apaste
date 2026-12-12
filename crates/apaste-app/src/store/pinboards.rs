use super::{AppStore, PinboardDialogMode};
use apaste_core::model::Pinboard;
use gpui_kit::Context;
use rust_i18n::t;
use std::sync::Arc;

impl AppStore {
    // --- Pinboard Navigation & Dialogs ---

    pub fn set_active_pinboard(&mut self, pinboard_id: String, cx: &mut Context<Self>) {
        if self.active_pinboard_id == pinboard_id {
            return;
        }
        self.active_pinboard_id = pinboard_id;
        self.reset_filter_and_refresh(cx);
    }

    pub fn cycle_pinboard(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(next) = self.next_pinboard_id(delta) else {
            return;
        };
        self.set_active_pinboard(next, cx);
    }

    pub(super) fn next_pinboard_id(&self, delta: isize) -> Option<String> {
        let mut ids = Vec::with_capacity(self.pinboards.len() + 1);
        ids.push("all".to_owned());
        for board in &self.pinboards {
            ids.push(board.id.clone());
        }
        if ids.len() <= 1 {
            return None;
        }
        let cur = ids
            .iter()
            .position(|id| id == &self.active_pinboard_id)
            .unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(ids.len() as isize) as usize;
        Some(ids[next].clone())
    }

    pub fn open_create_pinboard_dialog(&mut self, cx: &mut Context<Self>) {
        self.pinboard_dialog = Some(PinboardDialogMode::Create);
        cx.notify();
    }

    pub fn open_edit_pinboard_dialog(&mut self, board: &Pinboard, cx: &mut Context<Self>) {
        self.pinboard_dialog = Some(PinboardDialogMode::Edit {
            id: board.id.clone(),
            name: board.name.clone(),
            color: board.color.clone(),
        });
        cx.notify();
    }

    pub fn close_pinboard_dialog(&mut self, cx: &mut Context<Self>) {
        self.pinboard_dialog = None;
        cx.notify();
    }

    pub fn open_delete_pinboard_dialog(&mut self, board: Pinboard, cx: &mut Context<Self>) {
        self.deleting_pinboard = Some(board);
        cx.notify();
    }

    pub fn close_delete_pinboard_dialog(&mut self, cx: &mut Context<Self>) {
        self.deleting_pinboard = None;
        cx.notify();
    }

    // --- Pinboard Mutations & Clip Assignment ---

    pub fn create_pinboard(&mut self, name: String, color: Option<String>, cx: &mut Context<Self>) {
        self.spawn_engine_task(
            cx,
            move |engine| engine.create_pinboard(&name, color.as_deref()),
            |store, _, cx| {
                store.pinboard_dialog = None;
                store.refresh_all(cx);
            },
        );
    }

    pub fn update_pinboard(
        &mut self,
        id: String,
        name: Option<String>,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.spawn_engine_task(
            cx,
            move |engine| engine.update_pinboard(&id, name.as_deref(), color.as_deref(), None),
            |store, _, cx| {
                store.pinboard_dialog = None;
                store.refresh_all(cx);
            },
        );
    }

    pub fn delete_pinboard(&mut self, id: String, cx: &mut Context<Self>) {
        if self.active_pinboard_id == id {
            self.active_pinboard_id = "all".to_owned();
        }
        self.deleting_pinboard = None;
        self.spawn_engine_task(
            cx,
            move |engine| engine.delete_pinboard(&id),
            |store, _, cx| store.refresh_all(cx),
        );
    }

    pub fn reorder_pinboards(&mut self, ordered_ids: Vec<String>, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.reorder_pinboards(&ordered_ids) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(boards) => {
                    store.pinboards = boards;
                    cx.notify();
                }
                Err(err) => {
                    store.set_error(err.to_string(), cx);
                    store.refresh_all(cx);
                }
            });
        })
        .detach();
    }

    pub fn move_pinboard_by(&mut self, id: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(reordered) = self.compute_reordered_pinboards(id, delta) else {
            return;
        };
        self.reorder_pinboards(reordered, cx);
    }

    pub(super) fn compute_reordered_pinboards(
        &self,
        id: &str,
        delta: isize,
    ) -> Option<Vec<String>> {
        let mut ids: Vec<String> = self.pinboards.iter().map(|b| b.id.clone()).collect();
        let pos = ids.iter().position(|x| x == id)?;
        let target = pos as isize + delta;
        if target < 0 || target as usize >= ids.len() {
            return None;
        }
        ids.swap(pos, target as usize);
        Some(ids)
    }

    fn pinboard_name(&self, board_id: &str) -> String {
        self.pinboards
            .iter()
            .find(|b| b.id == board_id)
            .map(|b| b.name.clone())
            .unwrap_or_default()
    }

    pub fn assign_to_pinboard(
        &mut self,
        clip_id: String,
        board_id: String,
        cx: &mut Context<Self>,
    ) {
        let board_name = self.pinboard_name(&board_id);
        self.spawn_engine_task(
            cx,
            move |engine| engine.assign_pinboard(&clip_id, &board_id),
            move |store, (), cx| {
                store.set_status(
                    t!("status.addedToPinboard", name = board_name).into_owned(),
                    cx,
                );
                store.refresh_all(cx);
            },
        );
    }

    pub fn remove_from_pinboard(
        &mut self,
        clip_id: String,
        board_id: String,
        cx: &mut Context<Self>,
    ) {
        self.spawn_engine_task(
            cx,
            move |engine| engine.remove_from_pinboard(&clip_id, &board_id),
            |store, (), cx| {
                store.set_status(t!("status.removedFromPinboard").into_owned(), cx);
                store.refresh_all(cx);
            },
        );
    }

    pub fn move_clip_to_pinboard(
        &mut self,
        clip_id: String,
        from_board: String,
        to_board: String,
        cx: &mut Context<Self>,
    ) {
        let board_name = self.pinboard_name(&to_board);
        self.spawn_engine_task(
            cx,
            move |engine| {
                engine.assign_pinboard(&clip_id, &to_board)?;
                engine.remove_from_pinboard(&clip_id, &from_board)
            },
            move |store, (), cx| {
                store.set_status(
                    t!("status.movedToPinboard", name = board_name).into_owned(),
                    cx,
                );
                store.refresh_all(cx);
            },
        );
    }
}
