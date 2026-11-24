//! Shared instance-local editor. The renderer-owned RampSet remains authoritative.
use pion_ui::{RampInterpolation, ScalarRamp, MAX_RAMP_STOPS, scroll::SmoothScroll};
use crate::panel::{Control, DrawCommand, PanelDraw, PanelEdit, PanelKey, PanelValues, Rect};

#[derive(Clone, Copy)]
enum DragKind { Position, Value }
#[derive(Clone, Copy)]
struct Drag { control: Control, id: u32, before: ScalarRamp, last: ScalarRamp, kind: DragKind, origin_x: f32, threshold: bool }
#[derive(Default)]
pub(crate) struct RampEditor { control: Option<Control>, selected: u32, drag: Option<Drag>, scroll: SmoothScroll }

const CONTENT: f32 = 210.0;

fn area(size: (u32,u32), active: bool) -> Rect {
    let width = (size.0 as f32).min(380.0);
    let height = size.1 as f32;
    let top = crate::panel::header_height(size);
    let footer = 30.0_f32.min(height * 0.15);
    let available = (height - top - footer).max(0.0);
    Rect { x: size.0 as f32-width, y: top, width, height: if active { 210.0_f32.min(available * 0.48) } else { 0.0 } }
}
fn close_rect(a: Rect) -> Rect {
    if a.width <= 58.0 || a.height < 28.0 { return Rect { x: a.x, y: a.y, width: 0.0, height: 0.0 }; }
    let width = 58.0_f32.min(a.width);
    Rect { x: a.x + a.width - width, y: a.y, width, height: 28.0_f32.min(a.height) }
}
fn hit(r: Rect, p: [f32;2]) -> bool { p[0].is_finite() && p[1].is_finite() && p[0]>=r.x && p[0]<r.x+r.width && p[1]>=r.y && p[1]<r.y+r.height }
fn rect(out: &mut PanelDraw, bounds: Rect, color: [f32;4], clip: Rect) { out.commands.push(DrawCommand::Rect { bounds, color, clip }); }
fn text(out: &mut PanelDraw, pos: [f32;2], s: String, color: [f32;4], clip: Rect) { out.commands.push(DrawCommand::Text { position: pos, text:s, color, font_size:12.0, clip }); }
impl RampEditor {
    pub fn control(&self) -> Option<Control> { self.control }
    fn content(&self) -> f32 { CONTENT }
    pub fn height(&self, size:(u32,u32)) -> f32 { area(size,self.control.is_some()).height }
    pub fn contains(&self, p:[f32;2], size:(u32,u32)) -> bool { hit(area(size,self.control.is_some()),p) }
    pub fn is_dragging(&self) -> bool { self.drag.is_some() }
    pub fn select(&mut self, c:Control, values:&PanelValues) {
        if self.control != Some(c) { self.control=Some(c); self.selected=values.ramps.get(c.ramp_target().unwrap()).stops()[0].id; self.scroll.jump_to(0.0); }
    }
    pub fn cancel(&mut self) -> Option<PanelEdit> { self.drag.take().map(|d| PanelEdit::ramp(d.control,d.before)) }
    pub fn close(&mut self) -> Option<PanelEdit> {
        let edit = self.cancel();
        self.control = None;
        self.scroll.jump_to(0.0);
        edit
    }
    fn reconcile_selection(&mut self, ramp: &ScalarRamp) {
        if !ramp.stops().iter().any(|stop| stop.id == self.selected) { self.selected = ramp.stops()[0].id; }
    }
    #[cfg(test)]
    pub fn scroll(&mut self, delta: f32, size: (u32,u32)) { self.scroll_smooth(delta, size, true); }
    pub fn scroll_smooth(&mut self, delta: f32, size: (u32,u32), precise: bool) -> bool {
        if self.control.is_none() || !delta.is_finite() || self.is_dragging() { return false; }
        self.scroll.set_bounds(0.0, f64::from((self.content() - self.height(size)).max(0.0)))
            | self.scroll.scroll_by(f64::from(delta), precise)
    }
    pub fn cancel_scrolling(&mut self) -> bool { self.scroll.cancel() }
    pub fn scroll_animating(&self) -> bool { self.control.is_some() && self.scroll.is_animating() }
    pub fn advance_scroll(&mut self, dt: f64, size: (u32,u32), animate: bool) -> bool {
        if self.control.is_none() { return false; }
        self.scroll.set_bounds(0.0, f64::from((self.content() - self.height(size)).max(0.0)))
            | self.scroll.advance(dt, animate)
    }
    fn offset(&self, size:(u32,u32)) -> f32 { (self.scroll.position() as f32).clamp(0.0,(self.content()-self.height(size)).max(0.0)) }
    fn reveal(&mut self, top:f32, bottom:f32, size:(u32,u32)) {
        let height=self.height(size); let mut scroll=self.offset(size);
        if top<scroll { scroll=top; }
        if bottom>scroll+height { scroll=bottom-height; }
        self.scroll.set_bounds(0.0,f64::from((self.content()-height).max(0.0)));
        self.scroll.jump_to(f64::from(scroll));
    }
    fn coords(size:(u32,u32)) -> (Rect,f32,f32) {
        let a=area(size,true); let inset=20.0_f32.min(a.width*0.2);
        (a,a.x+inset,(a.width-inset*2.0).max(1.0))
    }
    pub fn pointer_down(&mut self, p:[f32;2], size:(u32,u32), values:&PanelValues) -> Option<PanelEdit> {
        self.cancel_scrolling();
        let c=self.control?;
        let (a,x,w)=Self::coords(size); if !hit(a,p) || a.height <= 0.0 || self.is_dragging() { return None; }
        if hit(close_rect(a),p) { return self.close(); }
        let mut ramp=*values.ramps.get(c.ramp_target()?);
        self.reconcile_selection(&ramp);
        let y=p[1]-a.y+self.offset(size); let f=((p[0]-x)/w).clamp(0.0,1.0);
        if y >= 30.0 && y < 88.0 {
            let stop=ramp.stops().iter().min_by(|l,r| (l.position-f).abs().total_cmp(&(r.position-f).abs()))?;
            self.selected=stop.id;
            self.drag=Some(Drag {control:c,id:stop.id,before:ramp,last:ramp,kind:DragKind::Position,origin_x:p[0],threshold:true});
            return None;
        }
        if y >= 90.0 && y < 116.0 {
            if p[0]<x || p[0]>=x+w { return None; }
            if f < 1.0/3.0 {
                if ramp.stops().len() == MAX_RAMP_STOPS { return None; }
                let stops=ramp.stops(); let pair=stops.windows(2).max_by(|a,b| (a[1].position-a[0].position).total_cmp(&(b[1].position-b[0].position)))?;
                let pos=(pair[0].position+pair[1].position)*0.5;
                let id=ramp.insert(pos,ramp.evaluate(pos))?; self.selected=id;
            } else if f < 2.0/3.0 {
                if !ramp.remove(self.selected) { return None; } self.selected=ramp.stops()[0].id;
            } else { cycle(&mut ramp); }
            return Some(PanelEdit::ramp(c,ramp));
        }
        let kind=if (120.0..164.0).contains(&y) { DragKind::Position } else if (166.0..210.0).contains(&y) { DragKind::Value } else { return None; };
        let id=self.selected; if !ramp.stops().iter().any(|s|s.id==id) { return None; }
        self.drag=Some(Drag {control:c,id,before:ramp,last:ramp,kind,origin_x:p[0],threshold:false});
        self.pointer_move(p,size)
    }
    pub fn pointer_move(&mut self,p:[f32;2],size:(u32,u32)) -> Option<PanelEdit> {
        if !p[0].is_finite() || !p[1].is_finite() { return None; }
        let (_,x,w)=Self::coords(size); let f=((p[0]-x)/w).clamp(0.0,1.0);
        let d=self.drag.as_mut()?;
        if d.threshold { if (p[0]-d.origin_x).abs() < 3.0 { return None; } d.threshold=false; }
        let stop=*d.last.stops().iter().find(|s|s.id==d.id)?;
        let (pos,val)=match d.kind { DragKind::Position=>(f,stop.value), DragKind::Value=>(stop.position,f) };
        if !d.last.set_stop(d.id,pos,val) { return None; }
        Some(PanelEdit::ramp(d.control,d.last))
    }
    pub fn pointer_up(&mut self,p:[f32;2],size:(u32,u32)) -> Option<PanelEdit> {
        let changed=self.pointer_move(p,size); let d=self.drag.take()?;
        changed.or_else(|| if d.last != d.before { Some(PanelEdit::ramp(d.control,d.last)) } else { None })
    }
    pub fn key(&mut self,key:PanelKey,shift:bool,values:&PanelValues,size:(u32,u32)) -> Option<PanelEdit> {
        match key {
            PanelKey::Up | PanelKey::Down | PanelKey::Insert | PanelKey::Delete | PanelKey::Activate | PanelKey::Interpolation => self.reveal(30.0,118.0,size),
            PanelKey::Left | PanelKey::Right | PanelKey::Home | PanelKey::End => if shift { self.reveal(166.0,210.0,size); } else { self.reveal(120.0,164.0,size); },
            _ => {}
        }
        let c=self.control?; let mut ramp=*values.ramps.get(c.ramp_target()?);
        self.reconcile_selection(&ramp);
        let stops=ramp.stops(); let index=stops.iter().position(|s|s.id==self.selected).unwrap_or(0);
        match key {
            PanelKey::Up => { self.selected=stops[index.saturating_sub(1)].id; return None; }
            PanelKey::Down => { self.selected=stops[(index+1).min(stops.len()-1)].id; return None; }
            PanelKey::Insert => {
                let pair=stops.windows(2).max_by(|a,b| (a[1].position-a[0].position).total_cmp(&(b[1].position-b[0].position)))?;
                let pos=(pair[0].position+pair[1].position)*0.5; self.selected=ramp.insert(pos,ramp.evaluate(pos))?;
            }
            PanelKey::Delete => { if !ramp.remove(self.selected) { return None; } self.selected=ramp.stops()[0].id; }
            PanelKey::Activate | PanelKey::Interpolation => cycle(&mut ramp),
            PanelKey::Left | PanelKey::Right | PanelKey::Home | PanelKey::End => {
                let stop=stops[index]; let current=if shift {stop.value} else {stop.position};
                let next=match key { PanelKey::Home=>0.0, PanelKey::End=>1.0, PanelKey::Left=>current-0.01, _=>current+0.01 };
                let (pos,val)=if shift {(stop.position,next)} else {(next,stop.value)};
                if !ramp.set_stop(stop.id,pos,val) { return None; }
            }
            _ => return None,
        }
        Some(PanelEdit::ramp(c,ramp))
    }
    pub fn draw(&self,out:&mut PanelDraw,size:(u32,u32),values:&PanelValues,forced:bool) {
        let Some(c)=self.control else { return; }; let Some(target)=c.ramp_target() else { return; };
        let ramp=values.ramps.get(target); let (a,x,w)=Self::coords(size); if a.height<=0.0 { return; }
        let fg=[1.0,1.0,1.0,1.0]; let accent=if forced {fg} else {[0.28,0.9,0.95,1.0]};
        rect(out,a,[0.045,0.09,0.14,1.0],a);
        let y=a.y-self.offset(size);
        let close=close_rect(a);
        let title_clip=Rect { width: if close.width > 0.0 { (close.x-a.x-4.0).max(0.0) } else { a.width }, ..a };
        let hint=match target {
            crate::ramps::RampTarget::CurveWidth | crate::ramps::RampTarget::ParticleSize => "原始尺寸 / 输出尺寸",
            _ => "随机分位 / 倍率 0–2",
        };
        text(out,[x,y+16.0],hint.into(),fg,title_clip);
        let stop=ramp.stops().iter().find(|s|s.id==self.selected).unwrap_or(&ramp.stops()[0]);
        let strip_y=y+32.0; let strip_h=16.0;
        for i in 0..64 { let v=ramp.evaluate((i as f32+0.5)/64.0); rect(out,Rect{x:x+w*i as f32/64.0,y:strip_y,width:w/64.0+0.5,height:strip_h},[v,v,v,1.0],a); }
        let graph_y=y+58.0; let graph_h=24.0;
        for i in 0..64 { let v=ramp.evaluate(i as f32/63.0); rect(out,Rect{x:x+w*i as f32/64.0,y:graph_y+(1.0-v)*graph_h,width:(w/64.0+1.0).max(1.0),height:2.0},accent,a); }
        for s in ramp.stops() { rect(out,Rect{x:x+w*s.position-3.0,y:strip_y+strip_h-2.0,width:6.0,height:7.0},if s.id==stop.id {accent} else {fg},a); }
        let muted=[0.45,0.5,0.55,1.0];
        let endpoint=stop.position<=0.0 || stop.position>=1.0;
        for (i,label,enabled) in [(0,if ramp.stops().len()>=MAX_RAMP_STOPS {"+ 上限"} else {"+ 添加"},ramp.stops().len()<MAX_RAMP_STOPS),(1,"− 删除",!endpoint),(2,match ramp.interpolation() { RampInterpolation::Linear=>"线性",RampInterpolation::Smooth=>"平滑",RampInterpolation::Constant=>"恒定" },true)] {
            let b=Rect{x:x+w*i as f32/3.0,y:y+90.0,width:w/3.0,height:26.0}; let color=if enabled {fg} else {muted};
            for edge in [Rect{height:1.0,..b},Rect{y:b.y+b.height-1.0,height:1.0,..b},Rect{width:1.0,..b},Rect{x:b.x+b.width-1.0,width:1.0,..b}] { rect(out,edge,color,a); }
            text(out,[b.x+5.0,b.y+5.0],label.into(),color,a);
        }
        let display=match target { crate::ramps::RampTarget::CurveWidth | crate::ramps::RampTarget::ParticleSize => format!("输出 {:.3}",stop.value), _ => format!("倍率 ×{:.3}",target.factor(stop.value)) };
        for (row,label,v) in [(120.0,format!("位置 {:.3}",stop.position),stop.position),(166.0,display,stop.value)] {
            let row_y=y+row; text(out,[x,row_y],label,fg,a);
            rect(out,Rect{x,y:row_y+25.0,width:w,height:2.0},[0.5,0.6,0.7,1.0],a);
            rect(out,Rect{x:x+w*v-3.0,y:row_y+22.0,width:6.0,height:8.0},accent,a);
        }
        let button=close;
        let title_bar=Rect { height: 16.0_f32.min(a.height), ..title_clip };
        rect(out,title_bar,[0.045,0.09,0.14,1.0],a);
        text(out,[x,a.y+2.0],format!("{}  {}/{}",target.label(),ramp.stops().len(),MAX_RAMP_STOPS),fg,title_clip);
        if button.width > 0.0 && button.height > 0.0 {
            rect(out,button,[0.12,0.24,0.3,1.0],a);
            text(out,[button.x+5.0,button.y+6.0],"完成 ×".into(),fg,button);
        }
    }
}
fn cycle(ramp:&mut ScalarRamp) { let next=match ramp.interpolation() { RampInterpolation::Linear=>RampInterpolation::Smooth, RampInterpolation::Smooth=>RampInterpolation::Constant, RampInterpolation::Constant=>RampInterpolation::Linear }; ramp.set_interpolation(next); }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scene_ramp_uses_shared_editor_and_cancel() {
        let values=PanelValues::default(); let mut editor=RampEditor::default(); let c=Control::CurveBrightnessRamp;
        editor.select(c,&values); let size=(800,800);
        let mut draw=PanelDraw::default(); editor.draw(&mut draw,size,&values,false);
        assert!(draw.commands.iter().any(|cmd| matches!(cmd, DrawCommand::Text { text, .. } if text == "随机分位 / 倍率 0–2")));
        let (a,x,w)=RampEditor::coords(size);
        editor.pointer_down([x+w*0.2,a.y+180.0],size,&values);
        assert!(editor.pointer_move([x+w*0.8,a.y+180.0],size).is_some());
        assert_eq!(editor.cancel().unwrap().ramp,Some(*values.ramps.get(crate::ramps::RampTarget::CurveBrightness)));
    }
    #[test]
    fn title_stays_visible_after_scroll_and_tiny_close_has_no_hit_area() {
        let values=PanelValues::default(); let size=(420,240); let mut editor=RampEditor::default();
        editor.select(Control::CurveWidthRamp,&values); editor.scroll(1000.0,size);
        let mut draw=PanelDraw::default(); editor.draw(&mut draw,size,&values,false);
        let a=area(size,true); let title=Control::CurveWidthRamp.ramp_target().unwrap().label();
        assert!(draw.commands.iter().any(|c| matches!(c,DrawCommand::Text {position,text,clip,..} if text.starts_with(title) && position[1] == a.y+2.0 && clip.height > 0.0)));
        for size in [(420,48),(420,78),(58,240)] {
            let button=close_rect(area(size,true)); assert_eq!(button.width,0.0); assert_eq!(button.height,0.0);
        }
    }
    #[test]
    fn authoritative_reset_draws_the_same_fallback_marker_and_value() {
        let values = PanelValues::default(); let size = (800, 800);
        let mut editor = RampEditor::default(); editor.select(Control::ParticleSizeRamp, &values); editor.selected = 27;
        let mut draw = PanelDraw::default(); editor.draw(&mut draw, size, &values, false);
        let (_, x, _) = RampEditor::coords(size);
        assert!(draw.commands.iter().any(|command| matches!(command,
            DrawCommand::Rect { bounds, color, .. } if bounds.x == x-3.0 && bounds.height == 7.0 && *color == [0.28,0.9,0.95,1.0])));
    }
    #[test]
    fn authoritative_reset_retires_missing_selected_id() {
        let values = PanelValues::default(); let size = (800, 800);
        let mut editor = RampEditor::default(); editor.select(Control::ParticleSizeRamp, &values);
        editor.selected = 27;
        let (area, x, width) = RampEditor::coords(size);
        let edit = editor.pointer_down([x+width*0.25, area.y+178.0], size, &values).unwrap();
        assert_eq!(editor.selected, 0); assert!(edit.ramp.is_some());
        assert_eq!(editor.cancel().unwrap().ramp, Some(*values.ramps.get(Control::ParticleSizeRamp.ramp_target().unwrap())));
        assert!(editor.pointer_up([x,area.y],size).is_none());
    }
    #[test]
    fn drag_cancel_restores_full_ramp_and_retires_capture() {
        let values=PanelValues::default(); let mut editor=RampEditor::default();
        editor.select(Control::CurveWidthRamp,&values);
        let size=(800,800); let (a,x,w)=RampEditor::coords(size);
        editor.pointer_down([x+w*0.2,a.y+180.0],size,&values);
        assert!(editor.is_dragging());
        let changed=editor.pointer_move([x+w*0.8,a.y+180.0],size).unwrap();
        assert_ne!(changed.ramp,Some(*values.ramps.get(Control::CurveWidthRamp.ramp_target().unwrap())));
        assert_eq!(editor.cancel().unwrap().ramp,Some(*values.ramps.get(Control::CurveWidthRamp.ramp_target().unwrap())));
        assert!(editor.pointer_up([x,a.y],size).is_none());
    }
    #[test]
    fn close_restores_full_snapshot_and_retires_capture() {
        let values=PanelValues::default(); let mut editor=RampEditor::default();
        let c=Control::CurveWidthRamp; let size=(800,800);
        editor.select(c,&values);
        let (a,x,w)=RampEditor::coords(size);
        editor.pointer_down([x+w*0.2,a.y+180.0],size,&values);
        assert!(editor.pointer_move([x+w*0.8,a.y+180.0],size).is_some());
        let button=close_rect(a);
        assert!(editor.pointer_down([button.x+1.0,button.y+1.0],size,&values).is_none());
        assert!(editor.is_dragging());
        assert_eq!(editor.close().unwrap().ramp,Some(*values.ramps.get(c.ramp_target().unwrap())));
        assert_eq!(editor.control(),None); assert_eq!(editor.height(size),0.0);
        assert!(!editor.contains([button.x+1.0,button.y+1.0],size));
        assert!(editor.pointer_up([x,a.y],size).is_none());
        editor.select(c,&values);
        assert!(editor.pointer_down([button.x+1.0,button.y+1.0],size,&values).is_none());
        assert_eq!(editor.control(),None); assert_eq!(editor.height(size),0.0);
    }
    #[test]
    fn keyboard_endpoints_capacity_and_selection() {
        let mut values=PanelValues::default(); let mut editor=RampEditor::default();
        let c=Control::ParticleSizeRamp; editor.select(c,&values);
        assert!(editor.key(PanelKey::Delete,false,&values,(800,800)).is_none());
        assert!(editor.key(PanelKey::Left,false,&values,(800,800)).is_none());
        assert!(editor.key(PanelKey::Right,true,&values,(800,800)).is_some());
        for _ in 2..MAX_RAMP_STOPS {
            let ramp=editor.key(PanelKey::Insert,false,&values,(800,800)).unwrap().ramp.unwrap();
            values.ramps.set(c.ramp_target().unwrap(),ramp);
        }
        assert!(editor.key(PanelKey::Insert,false,&values,(800,800)).is_none());
        assert!(editor.key(PanelKey::Delete,false,&values,(800,800)).is_some());
    }
}
