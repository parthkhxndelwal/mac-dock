//! The menu's window, from opening to closing.

use super::*;

impl Panel {
    pub(super) fn window(&mut self) -> Result<HWND> {
        if let Some(h) = self.hwnd.filter(|h| crate::system::apps::alive(*h)) {
            return Ok(h);
        }
        unsafe {
            let inst: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: inst,
                lpszClassName: w!("MacDockStart"),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            RegisterClassW(&class); // fails harmlessly the second time
            let h = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("MacDockStart"),
                w!("Start"),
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
            self.hwnd = Some(h);
            Ok(h)
        }
    }

    /// Show the menu until it is dismissed. Fails only if it never got on screen.
    pub(super) fn run(&mut self) -> Result<()> {
        let h = self.window()?;
        self.reset();
        self.adopt_latest();
        let before = unsafe { GetForegroundWindow() };
        self.advance(1.0 / 60.0);
        self.draw()?;
        self.present(h)?;
        if self.asked.is_none_or(|t| t.elapsed() > catalog::STALE) {
            if let Some(a) = &self.ask {
                let _ = a.send(icon_px(self.place.scale));
            }
            self.asked = Some(Instant::now());
        }
        unsafe {
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            let _ = ShowWindow(h, SW_SHOWNA);
            // Windows gives focus only to whoever had the last input, and after the Windows key
            // that was not us. An empty mouse event of our own makes it us.
            let nothing = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
            SendInput(&[nothing], size_of::<INPUT>() as i32);
            let _ = SetForegroundWindow(h);
            self.live(h, before);
            let _ = ShowWindow(h, SW_HIDE);
        }
        self.icons.borrow_mut().retain(|id, _| self.apps.iter().any(|a| a.id == *id));
        Ok(())
    }

    pub(super) fn present(&self, h: HWND) -> Result<()> {
        let (s, e) = (self.place.scale, ease(self.open));
        let (cw, ch) = (self.canvas.w, self.canvas.h);
        let m = self.place.monitor;
        let edge = (EDGE * s) as i32;
        let left = (self.place.x - cw / 2).clamp(m.left - edge + 4, (m.right - cw + edge - 4).max(m.left - edge + 4));
        let top = (self.place.bottom - ch + edge).max(m.top - edge);
        self.canvas.present_faded(h, left, top + ((1.0 - e) * 18.0 * s) as i32, (e * 255.0) as u8)
    }

    pub(super) unsafe fn live(&mut self, h: HWND, before: HWND) {
        EVENTS.take();
        let dock = HWND(DOCK.load(SeqCst) as *mut _);
        let (mut focused, mut dirty) = (false, true);
        let mut last = Instant::now();
        let mut asleep = false;
        let shut = |me: &mut Panel, hand_back: bool| {
            if !me.closing && hand_back && GetForegroundWindow() == h {
                let _ = SetForegroundWindow(before);
            }
            me.closing = true;
        };
        loop {
            // After a pause the first step is one frame, not the whole pause.
            let dt = if asleep { 1.0 / 60.0 } else { last.elapsed().as_secs_f32().min(0.034) };
            last = Instant::now();
            let busy = self.advance(dt);
            if self.closing && self.open <= 0.0 {
                return;
            }
            if busy || dirty {
                if self.draw().is_err() {
                    return;
                }
                let _ = self.present(h);
                let _ = DwmFlush(); // one frame per screen refresh
                dirty = false;
            } else {
                MsgWaitForMultipleObjectsEx(None, 50, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
            asleep = !busy;

            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.hwnd.is_invalid() {
                    match msg.message {
                        WM_ASK if self.closing => {
                            // Called again on its way out: turn round.
                            PLACE.lock().unwrap().take();
                            self.closing = false;
                            focused = false;
                            let _ = SetForegroundWindow(h);
                        }
                        WM_ASK => {
                            PLACE.lock().unwrap().take();
                            shut(self, true);
                        }
                        WM_SHUT | WM_QUIT => shut(self, false),
                        WM_NEWS => {
                            self.adopt_latest();
                            dirty = true;
                        }
                        _ => {}
                    }
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            for e in EVENTS.take() {
                if self.closing {
                    continue;
                }
                dirty = true;
                let mut out = self.handle(e);
                if let Out::Menu(id, at) = out {
                    let seen = ASKED.load(SeqCst);
                    out = self.show_menu(&id, at, seen);
                    if ASKED.load(SeqCst) != seen {
                        shut(self, true);
                    } else if out == Out::Stay {
                        let _ = SetForegroundWindow(h);
                        focused = false;
                    }
                    EVENTS.take();
                }
                match out {
                    Out::Close => shut(self, true),
                    Out::Run(a @ Action::Dock(_)) => {
                        perform(a);
                        let _ = SetForegroundWindow(h);
                        focused = false;
                    }
                    Out::Run(a) => {
                        perform(a);
                        shut(self, false);
                    }
                    _ => {}
                }
            }
            if self.closing {
                continue;
            }
            // Focus moved on, or never came and the user clicks elsewhere. The dock takes no
            // focus and closes the menu itself where that is wanted.
            let fg = GetForegroundWindow();
            focused |= fg == h;
            if fg != h && (focused || GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0) {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let under = GetAncestor(WindowFromPoint(p), GA_ROOT);
                if focused || (under != h && under != dock) {
                    shut(self, false);
                }
            }
        }
    }
}
