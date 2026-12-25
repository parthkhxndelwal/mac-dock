//! The panel's window, from opening to closing.

use super::*;

impl Panel {
    /// Show the panel until it is dismissed. Fails only if it never got on screen.
    pub(super) fn run(&mut self) -> Result<()> {
        unsafe {
            let inst: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: inst,
                lpszClassName: w!("MacDockQuick"),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            RegisterClassW(&class); // fails harmlessly the second time
            self.before = GetForegroundWindow();
            let h = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("MacDockQuick"),
                w!("Quick Settings"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(inst),
                None,
            )?;
            self.window = h;
            let result = self.show(h);
            // Hand the keyboard back, unless the user has already moved on to another window.
            self.forget_typed();
            self.keyboard(false);
            if result.is_ok() {
                self.leave(h);
            }
            let _ = DestroyWindow(h);
            result
        }
    }

    pub(super) fn put(&self, h: HWND) {
        let open = 1.0 - (1.0 - self.shown).powi(3);
        let _ = self.canvas.present_faded(
            h,
            self.corner.0,
            self.corner.1 + ((1.0 - open) * 16.0 * self.place.scale) as i32,
            (open * 255.0) as u8,
        );
        let _ = unsafe { DwmFlush() };
    }

    pub(super) fn leave(&mut self, h: HWND) {
        let (from, began) = (self.shown, Instant::now());
        while self.shown > 0.0 {
            self.shown = (from - began.elapsed().as_secs_f32() / 0.13).max(0.0);
            if self.draw().is_err() {
                return;
            }
            self.put(h);
        }
    }

    pub(super) unsafe fn show(&mut self, h: HWND) -> Result<()> {
        EVENTS.take();
        let raw = h.0 as isize;
        let shared = Arc::new(Mutex::new(State::default()));
        let work = controls::start(shared.clone(), (TRAY_ICON * self.place.scale).round() as usize, move || {
            let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_CHANGED, WPARAM(0), LPARAM(0));
        });
        // The quick readings arrive within a few frames: open with them rather than without.
        let asked = Instant::now();
        while asked.elapsed() < Duration::from_millis(90) {
            let s = shared.lock().unwrap();
            if s.volume != Read::Waiting && s.brightness != Read::Waiting && s.wifi != Read::Waiting {
                break;
            }
            drop(s);
            std::thread::sleep(Duration::from_millis(5));
        }
        self.adopt(shared.lock().unwrap().clone());

        let (cw, ch) = (self.canvas.w, self.canvas.h);
        let m = self.place.monitor;
        let edge = (EDGE * self.place.scale) as i32;
        let left = (self.place.x - cw / 2).clamp(m.left - edge + 4, (m.right - cw + edge - 4).max(m.left - edge + 4));
        let top = (self.place.bottom - ch + edge).max(m.top - edge);
        self.corner = (left, top);
        self.shown = 0.0;
        self.lamps = self.lamp_targets();
        self.draw()?;
        self.canvas.present_faded(h, left, top, 0)?;
        let _ = ShowWindow(h, SW_SHOWNA);
        // The keyboard stays where it is until there is something to type here.
        let opened = Instant::now();
        let mut started = false;
        // Asks about both every time: asking also resets the answer.
        #[allow(clippy::unnecessary_fold)]
        let clicked = || [VK_LBUTTON, VK_RBUTTON].iter().fold(false, |any, k| GetAsyncKeyState(k.0 as i32) != 0 || any);
        clicked(); // forget the click that opened this
        let mut dirty = false;
        let mut last = opened;
        let mut moving = true;
        let dock = HWND(DOCK.load(SeqCst) as *mut _);
        loop {
            if !moving {
                MsgWaitForMultipleObjectsEx(None, 50, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                last = Instant::now(); // time spent asleep is no part of any movement
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.hwnd.is_invalid() && matches!(msg.message, WM_TOGGLE | WM_SHUT | WM_QUIT) {
                    return Ok(());
                }
                if msg.hwnd.is_invalid() && msg.message == WM_ESCAPE {
                    EVENTS.with_borrow_mut(|q| q.push(Ev::Key(VK_ESCAPE)));
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            for e in EVENTS.take() {
                if matches!(e, Ev::Changed) {
                    let new = shared.lock().unwrap().clone();
                    self.adopt(new);
                }
                if self.handle(e, &work) {
                    return Ok(());
                }
                dirty = true;
            }
            // A switch Windows refused changes nothing, so nobody reports it: look again.
            if self.wanted.iter().flatten().any(|w| w.1.elapsed() > PATIENCE) {
                let new = shared.lock().unwrap().clone();
                self.adopt(new);
                dirty = true;
            }
            let dt = last.elapsed().as_secs_f32().clamp(0.004, 0.05);
            last = Instant::now();
            moving = self.step(dt);
            if self.shown < 1.0 {
                self.shown = (opened.elapsed().as_secs_f32() / 0.22).min(1.0);
                moving = true;
            }
            if self.ui.told.as_ref().is_some_and(|t| t.2.elapsed() > Duration::from_secs(3)) {
                self.ui.told = None;
                dirty = true;
            }
            dirty |= self.ui.asking || self.is_busy() || self.state.searching && self.page == Page::Devices;
            moving |= self.spark.is_some();
            if dirty || moving {
                self.render()?;
                self.put(h);
                dirty = false;
            }
            // A click elsewhere or another app coming forward closes the panel, unless it is waiting
            // for something to be typed, or for an answer the user should see. The dock closes the
            // panel itself where that is wanted.
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let under = GetAncestor(WindowFromPoint(p), GA_ROOT);
            let outside = clicked() && started && under != h && under != dock;
            started |= self.shown > 0.2;
            let fg = GetForegroundWindow();
            let left = !fg.is_invalid() && fg != self.before && fg != h && fg != dock;
            self.hold = self.hold.filter(|t| *t > Instant::now());
            let needed = self.ui.asking || self.is_busy() || self.state.question.is_some();
            if (outside && !needed) || (left && !needed && self.hold.is_none()) {
                return Ok(());
            }
        }
    }
}
