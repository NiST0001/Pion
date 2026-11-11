//! P3 synthetic chat slice. The diagnostic launcher and real dispatch remain unchanged.
use std::{collections::{BTreeMap,BTreeSet},sync::Arc};
use gpui::{div,prelude::*,px,rgb,Context,Entity,FocusHandle,ImageSource,MouseButton,ScrollHandle,Subscription,Window};
use gpui_base::{Scrollbar,ScrollbarMode,SelectableText,TextView,TextViewState};
use crate::{chat_fixture::FixtureSession,chat_state::Role,composer::{Composer,LocalPreview},theme::{self,NativePalette,CARD_RADIUS}};

struct RowView { text:Entity<TextViewState>, _observer:Subscription }
struct SessionView {
    fixture:FixtureSession, composer:Entity<Composer>, rows:BTreeMap<u64,RowView>, scroll:ScrollHandle,
    palette:NativePalette, active:bool, focus:FocusHandle, scroll_epoch:u64, consumed:u64, notice:&'static str,
    _preview:Subscription, _draft:Subscription,
}
impl SessionView {
    fn new(label:&'static str,window:&mut Window,cx:&mut Context<Self>) -> Self {
        let composer=cx.new(|cx|Composer::new(window,cx));
        let preview=cx.subscribe(&composer,|this,_,event:&LocalPreview,cx| {
            if event.receipt<=this.consumed { return; }
            this.consumed=event.receipt;
            if !this.active { return; } // No hidden-view dispatch or late automatic replay.
            let result=this.fixture.preview(&event.text);
            this.notice=match result {
                Ok(())=>"本地预览已加入合成会话；草稿保持原样。",
                Err("native slash dispatch pending")=>"斜杠命令已本地拦截，原生目录接线待完成。",
                Err("fixture reply still open")=>"请先完成合成分片或空终态；steer/队列接线待完成。",
                Err(_)=>"合成投影失败；草稿保持原样。",
            };
            this.sync_rows(cx); cx.notify();
        });
        let draft=cx.observe(&composer,|this,editor,cx| {
            let value=editor.read(cx).draft_text(cx); this.fixture.state.set_draft(value); cx.notify();
        });
        let mut this=Self {fixture:FixtureSession::new(label,1).expect("static synthetic fixture"),composer,
            rows:BTreeMap::new(),scroll:ScrollHandle::new(),palette:NativePalette::default(),active:false,
            focus:cx.focus_handle(),scroll_epoch:0,consumed:0,notice:"合成数据 · 无 Node/SDK/模型连接",_preview:preview,_draft:draft};
        this.sync_rows(cx); this
    }
    fn sync_rows(&mut self,cx:&mut Context<Self>) {
        let mut visible=BTreeSet::new();
        for entry in self.fixture.state.entries() {
            let key=self.fixture.state.render_key(&entry.id).expect("display render identity");
            visible.insert(key);
            if let Some(row)=self.rows.get(&key) {
                row.text.update(cx,|text,cx|text.set_text(&entry.text,cx));
            } else {
                let text=cx.new(|cx|TextViewState::markdown(&entry.text,cx).selectable(true));
                let observer=cx.observe(&text,|_,_,cx|cx.notify());
                self.rows.insert(key,RowView {text,_observer:observer});
            }
        }
        self.rows.retain(|key,_|visible.contains(key));
    }
    fn set_palette(&mut self,palette:NativePalette,cx:&mut Context<Self>) {
        self.palette=palette; self.composer.update(cx,|editor,cx|editor.set_palette(palette,cx)); cx.notify();
    }
    fn set_active(&mut self,active:bool,selection:u64,cx:&mut Context<Self>) {
        let Some(epoch)=self.scroll_epoch.checked_add(1) else { self.active=false; self.notice="阅读代际已用尽。"; return; };
        self.active=active; self.scroll_epoch=epoch;
        if !active { let _=self.fixture.state.retire_reading(); }
        if active && self.fixture.activate(selection).is_err() { self.notice="合成会话读取失败；原视图保留。"; }
        self.sync_rows(cx); cx.notify();
    }
    fn gesture(&mut self,cx:&mut Context<Self>) {
        let Some(epoch)=self.scroll_epoch.checked_add(1) else { self.active=false; self.notice="阅读代际已用尽。"; return; };
        self.scroll_epoch=epoch;
        let _=self.fixture.state.user_reading(None,false); cx.notify();
    }
    fn at_bottom(&self)->bool { (self.scroll.offset().y+self.scroll.max_offset().y).abs()<=px(1.) }
}
impl Render for SessionView {
    fn render(&mut self,window:&mut Window,cx:&mut Context<Self>)->impl IntoElement {
        let c=self.palette.colors();
        if self.active && self.fixture.state.follows_end() {
            let epoch=self.scroll_epoch; let scope=self.fixture.state.scope().clone();
            cx.on_next_frame(window,move |this,_,cx| {
                if this.active && this.scroll_epoch==epoch && this.fixture.state.scope()==&scope && this.fixture.state.follows_end() && !this.at_bottom() {
                    this.scroll.scroll_to_bottom(); cx.notify();
                }
            });
        }
        let mut timeline=div().id("p3-timeline").size_full().min_h_0().p_4().flex().flex_col().gap_3()
            .overflow_y_scroll().track_scroll(&self.scroll)
            .on_scroll(cx.listener(|this,_,_,cx|this.gesture(cx)))
            .on_mouse_down(MouseButton::Left,cx.listener(|this,_,window,cx|{this.focus.focus(window,cx);this.gesture(cx)}));
        for entry in self.fixture.state.entries() {
            let key=self.fixture.state.render_key(&entry.id).expect("display render identity");
            let label=match entry.role {Role::User=>"用户（合成）",Role::Assistant=>"助手（合成）",Role::Thinking=>"思考（合成）",Role::Tool=>"工具（合成）",Role::System=>"样本说明"};
            let row=&self.rows[&key];
            timeline=timeline.child(div().id(("p3-entry",key)).w_full().flex_shrink_0().p_4()
                .rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border)).bg(rgb(c.surface))
                .child(div().mb_2().text_size(px(11.)).text_color(rgb(c.muted)).child(label))
                .child(if entry.role==Role::User {
                    SelectableText::new(("p3-user",key),entry.text.clone()).into_any_element()
                } else {
                    TextView::new(&row.text).on_link_click(|_,_,_,_|{})
                        .image_source(|_|ImageSource::Custom(Arc::new(|_,_|None))).into_any_element()
                })
                .when(entry.text.is_empty(),|view|view.child(div().text_size(px(11.)).text_color(rgb(c.muted))
                    .child(if entry.final_body {"空终态正文"}else{"等待手动合成分片"}))));
        }
        div().id("p3-session").track_focus(&self.focus).size_full().min_h_0().flex().flex_col().text_color(rgb(c.text))
            .on_action(cx.listener(|_,_:&gpui_base::input::Copy,window,cx| {
                if !crate::selection::copy_selected(window,cx) { cx.propagate(); }
            }))
            .child(div().px_4().py_2().flex_shrink_0().flex().flex_wrap().gap_2()
                .child(theme::button("p3-next","下一片",self.palette).on_click(cx.listener(|this,_,_,cx| {
                    this.notice=match this.fixture.next_chunk(){Ok(true)=>"合成分片已追加。",Ok(false)=>"暂无可追加的合成分片。",Err(_)=>"合成分片失败，原视图保留。"}; this.sync_rows(cx); cx.notify();
                })))
                .child(theme::button("p3-empty","空终态",self.palette).on_click(cx.listener(|this,_,_,cx| {
                    this.notice=match this.fixture.empty_final(){Ok(true)=>"已处理合成空终态。",Ok(false)=>"暂无所属合成回复。",Err(_)=>"合成终态失败。"}; this.sync_rows(cx); cx.notify();
                })))
                .child(theme::button("p3-hold","暂存旧历史",self.palette).on_click(cx.listener(|this,_,_,cx| {
                    this.notice=if this.fixture.hold_history().is_ok(){"旧历史回执已暂存（合成）。"}else{"已有在途读取或合成读取失败。"}; cx.notify();
                })))
                .child(theme::button("p3-deliver","交付旧历史",self.palette).on_click(cx.listener(|this,_,_,cx| {
                    this.notice=match this.fixture.deliver_history(){Ok(true)=>"历史已归并；较新实时正文保留。",Ok(false)=>"旧选择回执已退休。",Err(_)=>"暂无可交付回执或读取失败。"}; this.sync_rows(cx); cx.notify();
                })))
                .child(theme::button("p3-fail","模拟读错",self.palette).on_click(cx.listener(|this,_,_,cx| {
                    this.notice=if this.fixture.fail_history().is_ok(){"模拟读取失败，原正文与草稿保留。"}else{"读取仍占槽或合成通道异常。"}; this.sync_rows(cx); cx.notify();
                })))
                .child(theme::button("p3-bottom","回到底部",self.palette).on_click(cx.listener(|this,_,window,cx| {
                    this.gesture(cx); this.scroll.scroll_to_bottom();
                    let epoch=this.scroll_epoch; let scope=this.fixture.state.scope().clone();
                    cx.on_next_frame(window,move |this,_,cx| {
                        if this.active && this.scroll_epoch==epoch && this.fixture.state.scope()==&scope && this.at_bottom() {
                            let _=this.fixture.state.user_reading(None,true); cx.notify();
                        }
                    });
                }))))
            .child(div().px_4().pb_2().text_size(px(11.)).text_color(rgb(c.muted))
                .child(if self.fixture.state.history_error().is_some(){"历史读取失败 · 保留已有内容"}else{self.notice}))
            .child(div().relative().flex_1().min_h_0().child(timeline)
                .child(Scrollbar::vertical(&self.scroll).id("p3-scrollbar").mode(ScrollbarMode::Always)))
            .child(div().flex_shrink_0().p_4().border_t_1().border_color(rgb(c.border)).child(self.composer.clone()))
    }
}

pub struct ChatLab { sessions:[Entity<SessionView>;2], active:usize, visible:bool, selection:u64, palette:NativePalette }
impl ChatLab {
    pub fn new(window:&mut Window,cx:&mut Context<Self>)->Self {
        Self {sessions:[cx.new(|cx|SessionView::new("a",window,cx)),cx.new(|cx|SessionView::new("b",window,cx))],
            active:0,visible:false,selection:1,palette:NativePalette::default()}
    }
    pub fn set_palette(&mut self,palette:NativePalette,cx:&mut Context<Self>) {
        self.palette=palette; for session in &self.sessions { session.update(cx,|view,cx|view.set_palette(palette,cx)); } cx.notify();
    }
    pub fn set_active(&mut self,visible:bool,cx:&mut Context<Self>) {
        if self.visible==visible{return;}
        let Some(selection)=self.selection.checked_add(1) else{return;}; self.selection=selection; self.visible=visible;
        for (index,session) in self.sessions.iter().enumerate(){session.update(cx,|view,cx|view.set_active(visible&&self.active==index,selection,cx));} cx.notify();
    }
    fn select(&mut self,index:usize,cx:&mut Context<Self>) {
        if index==self.active || index>=self.sessions.len(){return;}
        let Some(selection)=self.selection.checked_add(1) else{return;}; self.selection=selection; self.active=index;
        for (i,session) in self.sessions.iter().enumerate(){session.update(cx,|view,cx|view.set_active(self.visible&&i==index,selection,cx));} cx.notify();
    }
}
impl Render for ChatLab {
    fn render(&mut self,_:&mut Window,cx:&mut Context<Self>)->impl IntoElement {
        let c=self.palette.colors();
        div().size_full().min_h_0().flex().flex_col().bg(rgb(c.background))
            .child(div().px_4().py_2().flex_shrink_0().flex().gap_2()
                .child(theme::button("p3-session-a","合成会话 A",self.palette).on_click(cx.listener(|this,_,_,cx|this.select(0,cx))))
                .child(theme::button("p3-session-b","合成会话 B",self.palette).on_click(cx.listener(|this,_,_,cx|this.select(1,cx)))))
            .child(div().px_4().pb_2().flex_shrink_0().text_size(px(11.)).text_color(rgb(c.muted))
                .child("P3 合成纵切 · Enter 投影本地预览 · 真实发送/steer/队列/附件待接线"))
            .child(div().flex_1().min_h_0().child(self.sessions[self.active].clone()))
    }
}
