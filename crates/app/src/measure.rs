//! Opt-in UI timing probe. Never launches commands or changes the checkout.
use super::*;
use std::time::Instant;

pub struct Probe {
    start: Instant,
    last: Instant,
    first: Option<Duration>,
    all: Option<Duration>,
    switches: Vec<u128>,
    scroll: Vec<u128>,
}

const SWITCHES: usize = 10;
const FRAMES: usize = 120;

impl Probe {
    pub fn new() -> Self {
        let start = Instant::now();
        Self {
            start,
            last: start,
            first: None,
            all: None,
            switches: Vec::new(),
            scroll: Vec::new(),
        }
    }
}

impl Workspace {
    pub fn measure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(probe) = self.probe.as_mut() else {
            return;
        };
        if self.projects.iter().any(|p| p.error.is_some()) {
            self.probe = None;
            eprintln!("Benchmark stopped because a project failed to load.");
            return;
        }
        if !self.projects[0].loading() && probe.first.is_none() {
            probe.first = Some(probe.start.elapsed());
        }
        if self.projects.iter().any(Project::loading) || self.measuring {
            return;
        }
        self.measuring = true;
        cx.on_next_frame(window,|this,_,cx|{
            let Some(probe)=this.probe.as_mut() else{return;};
            let now=Instant::now();
            if probe.all.is_none() {probe.all=Some(now-probe.start);}
            else if probe.switches.len()<SWITCHES {probe.switches.push((now-probe.last).as_micros());}
            else {probe.scroll.push((now-probe.last).as_micros());}
            probe.last=now;
            if probe.switches.len()<SWITCHES {
                this.active=if this.active==0 {this.projects.len()-1}else{0};
            }else if probe.scroll.len()<FRAMES{
                let p=&mut this.projects[0];
                this.active=0;
                p.focused=false;
                let dest=probe.scroll.len()*p.layout.rows.saturating_sub(1)/(FRAMES-1);
                p.scroll.scroll_to_item_strict(dest,ScrollStrategy::Top);
            }else{
                let mut sample=this.probe.take().unwrap();
                sample.switches.sort_unstable();
                sample.scroll.sort_unstable();
                println!("STORE_BENCH pid={} projects={} rows={} first_render_us={} all_frame_us={} switch_us={:?} scroll_p50_us={} scroll_p95_us={} scroll_max_us={}",
                    std::process::id(),this.projects.len(),this.projects[0].layout.rows,sample.first.unwrap_or_default().as_micros(),
                    sample.all.unwrap_or_default().as_micros(),sample.switches,sample.scroll[FRAMES/2],sample.scroll[FRAMES*95/100],sample.scroll[FRAMES-1]);
                cx.spawn(async move |_,cx|{
                    cx.background_executor().timer(Duration::from_secs(95)).await;
                    cx.update(|cx|cx.quit());
                }).detach();
                return;
            }
            this.measuring=false;
            cx.notify();
        });
    }
}
