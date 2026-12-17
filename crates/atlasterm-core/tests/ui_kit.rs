//! Headless tests for `atlasterm_core::ui_kit` (spec 08 §3).
//!
//! Run with `cargo test -p atlasterm-core ui_kit`.

mod ui_kit {
    use atlasterm_core::theme::ThemeVariant;
    use atlasterm_core::ui_kit::*;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    // ----- palette --------------------------------------------------------

    #[test]
    fn palette_dark_hex_values() {
        let p = UiPalette::atlas_dark();
        assert_eq!(p.variant, ThemeVariant::Dark);
        assert_eq!(p.canvas.to_hex(), "#0D1117");
        assert_eq!(p.panel.to_hex(), "#161B22");
        assert_eq!(p.elevated.to_hex(), "#21262D");
        assert_eq!(p.hover().to_hex(), "#21262D");
        assert_eq!(p.border.to_hex(), "#30363D");
        assert_eq!(p.text.to_hex(), "#E6EDF3");
        assert_eq!(p.muted.to_hex(), "#8B949E");
        assert_eq!(p.blocked.to_hex(), "#F5A524");
        assert_eq!(p.done.to_hex(), "#3FB950");
        assert_eq!(p.working.to_hex(), "#58A6FF");
    }

    #[test]
    fn palette_light_hex_values() {
        let p = UiPalette::atlas_light();
        assert_eq!(p.variant, ThemeVariant::Light);
        assert_eq!(p.canvas.to_hex(), "#FFFFFF");
        assert_eq!(p.panel.to_hex(), "#F6F8FA");
        assert_eq!(p.elevated.to_hex(), "#EAEEF2");
        assert_eq!(p.border.to_hex(), "#D0D7DE");
        assert_eq!(p.text.to_hex(), "#1F2328");
        assert_eq!(p.muted.to_hex(), "#656D76");
        assert_eq!(p.blocked.to_hex(), "#9A6700");
        assert_eq!(p.done.to_hex(), "#1A7F37");
        assert_eq!(p.working.to_hex(), "#0969DA");
    }

    #[test]
    fn palette_selected_by_variant() {
        assert_eq!(
            UiPalette::for_variant(ThemeVariant::Dark),
            UiPalette::atlas_dark()
        );
        assert_eq!(
            UiPalette::for_variant(ThemeVariant::Light),
            UiPalette::atlas_light()
        );
        assert_eq!(UiPalette::default(), UiPalette::atlas_dark());
    }

    // ----- geometry -------------------------------------------------------

    #[test]
    fn rect_splits() {
        let r = Rect::new(10.0, 20.0, 300.0, 200.0);
        let (sidebar, rest) = r.split_left(80.0);
        assert_eq!(sidebar, Rect::new(10.0, 20.0, 80.0, 200.0));
        assert_eq!(rest, Rect::new(90.0, 20.0, 220.0, 200.0));

        let (main, inspector) = r.split_right(100.0);
        assert_eq!(main, Rect::new(10.0, 20.0, 200.0, 200.0));
        assert_eq!(inspector, Rect::new(210.0, 20.0, 100.0, 200.0));

        let (header, body) = r.split_top(30.0);
        assert_eq!(header, Rect::new(10.0, 20.0, 300.0, 30.0));
        assert_eq!(body, Rect::new(10.0, 50.0, 300.0, 170.0));

        let (body, footer) = r.split_bottom(24.0);
        assert_eq!(body, Rect::new(10.0, 20.0, 300.0, 176.0));
        assert_eq!(footer, Rect::new(10.0, 196.0, 300.0, 24.0));

        // Oversized splits clamp instead of going negative.
        let (all, none) = r.split_left(1000.0);
        assert_eq!(all, r);
        assert_eq!(none.width, 0.0);
        assert!(none.is_empty());

        let cols = Rect::new(0.0, 0.0, 210.0, 50.0).columns(2, 10.0);
        assert_eq!(cols[0], Rect::new(0.0, 0.0, 100.0, 50.0));
        assert_eq!(cols[1], Rect::new(110.0, 0.0, 100.0, 50.0));
        let rows = Rect::new(0.0, 0.0, 50.0, 100.0).rows(4, 0.0);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[3], Rect::new(0.0, 75.0, 50.0, 25.0));
    }

    #[test]
    fn rect_padding_inset_contains() {
        let r = Rect::new(0.0, 0.0, 100.0, 50.0);
        assert_eq!(
            r.pad(Insets::new(1.0, 2.0, 3.0, 4.0)),
            Rect::new(1.0, 2.0, 96.0, 44.0)
        );
        assert_eq!(r.pad(Insets::uniform(8.0)), Rect::new(8.0, 8.0, 84.0, 34.0));
        assert_eq!(r.inset(10.0, 5.0), Rect::new(10.0, 5.0, 80.0, 40.0));
        assert_eq!(r.inset(60.0, 30.0).width, 0.0);
        assert_eq!(r.inset(60.0, 30.0).height, 0.0);

        assert!(r.contains(Point::new(0.0, 0.0)));
        assert!(r.contains(Point::new(99.9, 49.9)));
        assert!(!r.contains(Point::new(100.0, 10.0)));
        assert!(!r.contains(Point::new(10.0, 50.0)));
        assert!(!r.contains(Point::new(-0.1, 10.0)));
        assert_eq!(r.center(), Point::new(50.0, 25.0));
        assert_eq!(
            r.intersect(&Rect::new(50.0, 25.0, 100.0, 100.0)),
            Rect::new(50.0, 25.0, 50.0, 25.0)
        );
    }

    // ----- hit registry ---------------------------------------------------

    const A: HitId = HitId(1);
    const B: HitId = HitId(2);

    fn registry() -> HitRegistry {
        let mut h = HitRegistry::new();
        h.begin_frame();
        h.register_with_tooltip(
            A,
            Rect::new(0.0, 0.0, 100.0, 100.0),
            CursorShape::Hand,
            "New session",
        );
        // B overlaps A's bottom-right corner and is registered later (on top).
        h.register(
            B,
            Rect::new(50.0, 50.0, 100.0, 100.0),
            CursorShape::ResizeHorizontal,
        );
        h
    }

    #[test]
    fn hit_hover_topmost_wins_with_cursor_and_tooltip() {
        let mut h = registry();
        assert_eq!(h.hovered(), None);
        assert_eq!(h.cursor(), CursorShape::Arrow);

        assert_eq!(h.pointer_move(Point::new(10.0, 10.0)), None);
        assert_eq!(h.hovered(), Some(A));
        assert!(h.is_hovered(A));
        assert_eq!(h.cursor(), CursorShape::Hand);
        assert_eq!(h.tooltip(), Some("New session"));

        h.pointer_move(Point::new(75.0, 75.0));
        assert_eq!(h.hovered(), Some(B));
        assert_eq!(h.cursor(), CursorShape::ResizeHorizontal);
        assert_eq!(h.tooltip(), None);

        h.pointer_move(Point::new(500.0, 500.0));
        assert_eq!(h.hovered(), None);

        h.pointer_move(Point::new(10.0, 10.0));
        h.pointer_leave();
        assert_eq!(h.hovered(), None);
    }

    #[test]
    fn hit_hover_survives_new_frame() {
        let mut h = registry();
        h.pointer_move(Point::new(10.0, 10.0));
        h.begin_frame();
        assert_eq!(h.hovered(), None);
        h.register(A, Rect::new(0.0, 0.0, 20.0, 20.0), CursorShape::Arrow);
        assert_eq!(h.hovered(), Some(A));
    }

    #[test]
    fn hit_click_requires_release_over_same_region() {
        let mut h = registry();
        assert_eq!(
            h.pointer_down(Point::new(10.0, 10.0), MouseButton::Left),
            Some(A)
        );
        assert_eq!(h.pressed(), Some(A));
        assert!(h.is_active(A));
        assert_eq!(
            h.pointer_up(Point::new(12.0, 12.0), MouseButton::Left, 0),
            Some(HitEvent::Click(A))
        );
        assert_eq!(h.pressed(), None);

        // Press on A, release outside: no click.
        h.pointer_down(Point::new(10.0, 10.0), MouseButton::Left);
        assert_eq!(
            h.pointer_up(Point::new(400.0, 400.0), MouseButton::Left, 5_000),
            None
        );

        // Press on empty space: nothing pressed.
        assert_eq!(
            h.pointer_down(Point::new(400.0, 400.0), MouseButton::Left),
            None
        );
        assert_eq!(
            h.pointer_up(Point::new(400.0, 400.0), MouseButton::Left, 6_000),
            None
        );
    }

    #[test]
    fn hit_double_click_within_interval() {
        let mut h = registry();
        let p = Point::new(10.0, 10.0);
        h.pointer_down(p, MouseButton::Left);
        assert_eq!(
            h.pointer_up(p, MouseButton::Left, 1_000),
            Some(HitEvent::Click(A))
        );
        h.pointer_down(p, MouseButton::Left);
        assert_eq!(
            h.pointer_up(p, MouseButton::Left, 1_000 + DOUBLE_CLICK_MS),
            Some(HitEvent::DoubleClick(A))
        );
        // A third click starts a new sequence.
        h.pointer_down(p, MouseButton::Left);
        assert_eq!(
            h.pointer_up(p, MouseButton::Left, 1_600),
            Some(HitEvent::Click(A))
        );

        // Too slow: two single clicks.
        h.pointer_down(p, MouseButton::Left);
        assert_eq!(
            h.pointer_up(p, MouseButton::Left, 1_600 + DOUBLE_CLICK_MS + 1),
            Some(HitEvent::Click(A))
        );

        // Second click on a different region is not a double-click.
        let q = Point::new(120.0, 120.0);
        h.pointer_down(q, MouseButton::Left);
        assert_eq!(
            h.pointer_up(q, MouseButton::Left, 2_200),
            Some(HitEvent::Click(B))
        );
    }

    #[test]
    fn hit_right_click() {
        let mut h = registry();
        let p = Point::new(120.0, 120.0);
        assert_eq!(h.pointer_down(p, MouseButton::Right), Some(B));
        // A left release does not end a right press.
        assert_eq!(h.pointer_up(p, MouseButton::Left, 0), None);
        assert_eq!(
            h.pointer_up(p, MouseButton::Right, 0),
            Some(HitEvent::RightClick(B))
        );
    }

    #[test]
    fn hit_drag_reports_total_and_delta() {
        let mut h = registry();
        h.pointer_down(Point::new(60.0, 60.0), MouseButton::Left);
        assert_eq!(
            h.pointer_move(Point::new(70.0, 65.0)),
            Some(HitEvent::Drag {
                id: B,
                total: Point::new(10.0, 5.0),
                delta: Point::new(10.0, 5.0),
            })
        );
        // Dragging outside every region still reports against the pressed one
        // and keeps its cursor.
        assert_eq!(
            h.pointer_move(Point::new(300.0, 61.0)),
            Some(HitEvent::Drag {
                id: B,
                total: Point::new(240.0, 1.0),
                delta: Point::new(230.0, -4.0),
            })
        );
        assert_eq!(h.cursor(), CursorShape::ResizeHorizontal);
        assert!(!h.is_active(B));
        h.pointer_up(Point::new(300.0, 61.0), MouseButton::Left, 0);
        assert_eq!(h.pointer_move(Point::new(301.0, 61.0)), None);
    }

    #[test]
    fn hit_cancel_press() {
        let mut h = registry();
        h.pointer_down(Point::new(10.0, 10.0), MouseButton::Left);
        h.cancel_press();
        assert_eq!(
            h.pointer_up(Point::new(10.0, 10.0), MouseButton::Left, 0),
            None
        );
    }

    // ----- hold tracker ---------------------------------------------------

    #[test]
    fn hold_completes_at_three_seconds() {
        let mut t = HoldTracker::new();
        assert_eq!(t.poll(0), HoldStatus::Idle);
        assert_eq!(t.progress(0), 0.0);
        t.press(Point::new(5.0, 5.0), 1_000);
        assert!(t.is_active());
        assert!(approx(t.progress(1_000), 0.0));
        assert!(approx(t.progress(2_500), 0.5));
        assert_eq!(t.remaining_ms(2_500), Some(1_500));
        match t.poll(2_500) {
            HoldStatus::Holding(p) => assert!(approx(p, 0.5)),
            other => panic!("expected Holding, got {other:?}"),
        }
        assert!(!t.is_complete(3_999));
        assert!(t.is_complete(1_000 + HOLD_DURATION_MS));
        assert_eq!(t.poll(4_000), HoldStatus::Completed);
        // Completion is reported once.
        assert_eq!(t.poll(4_500), HoldStatus::Idle);
        assert_eq!(t.progress(10_000), 1.0);
    }

    #[test]
    fn hold_small_movement_keeps_holding() {
        let mut t = HoldTracker::new();
        t.press(Point::new(0.0, 0.0), 0);
        assert!(!t.pointer_move(Point::new(3.0, 2.0)));
        assert!(!t.pointer_move(Point::new(HOLD_CANCEL_DISTANCE, 0.0)));
        assert!(t.is_active());
        assert_eq!(t.poll(3_000), HoldStatus::Completed);
    }

    #[test]
    fn hold_cancels_on_movement_over_four_px() {
        let mut t = HoldTracker::new();
        t.press(Point::new(0.0, 0.0), 0);
        assert!(t.pointer_move(Point::new(3.0, 3.0))); // ~4.24 px
        assert!(!t.is_active());
        assert_eq!(t.progress(3_000), 0.0);
        assert_eq!(t.poll(3_000), HoldStatus::Idle);
    }

    #[test]
    fn hold_cancels_on_release() {
        let mut t = HoldTracker::new();
        t.press(Point::new(0.0, 0.0), 0);
        t.release();
        assert_eq!(t.poll(5_000), HoldStatus::Idle);
        // A fresh press restarts from zero.
        t.press(Point::new(0.0, 0.0), 6_000);
        assert!(approx(t.progress(7_500), 0.5));
    }

    // ----- text input -----------------------------------------------------

    const M: MonospaceMeasure = MonospaceMeasure {
        char_width: 10.0,
        line_height: 20.0,
    };

    fn key(s: &mut TextInputState, k: TextKey, mods: KeyModifiers) -> TextInputOutcome {
        s.handle_key(k, mods, &mut MemoryClipboard::default())
    }

    fn type_str(s: &mut TextInputState, text: &str) {
        for c in text.chars() {
            key(s, TextKey::Char(c), KeyModifiers::NONE);
        }
    }

    #[test]
    fn text_typing_and_caret_movement() {
        let mut s = TextInputState::single_line("");
        type_str(&mut s, "héllo");
        assert_eq!(s.text(), "héllo");
        assert_eq!(s.caret(), "héllo".len());

        key(&mut s, TextKey::Left, KeyModifiers::NONE);
        key(&mut s, TextKey::Left, KeyModifiers::NONE);
        key(&mut s, TextKey::Left, KeyModifiers::NONE);
        key(&mut s, TextKey::Left, KeyModifiers::NONE);
        assert_eq!(s.caret(), 1); // after 'h', before the 2-byte 'é'
        key(&mut s, TextKey::Right, KeyModifiers::NONE);
        assert_eq!(s.caret(), 3);
        key(&mut s, TextKey::Home, KeyModifiers::NONE);
        assert_eq!(s.caret(), 0);
        key(&mut s, TextKey::Left, KeyModifiers::NONE);
        assert_eq!(s.caret(), 0);
        key(&mut s, TextKey::End, KeyModifiers::NONE);
        assert_eq!(s.caret(), s.text().len());
        key(&mut s, TextKey::Right, KeyModifiers::NONE);
        assert_eq!(s.caret(), s.text().len());

        key(&mut s, TextKey::Backspace, KeyModifiers::NONE);
        assert_eq!(s.text(), "héll");
        key(&mut s, TextKey::Home, KeyModifiers::NONE);
        key(&mut s, TextKey::Delete, KeyModifiers::NONE);
        assert_eq!(s.text(), "éll");
        assert_eq!(
            key(&mut s, TextKey::Backspace, KeyModifiers::NONE),
            TextInputOutcome::Handled
        );
    }

    #[test]
    fn text_multiline_up_down_home_end() {
        let mut s = TextInputState::multi_line("abcdef\nxy\n12345");
        // Caret at end of "12345" (col 5).
        key(&mut s, TextKey::Up, KeyModifiers::NONE);
        assert_eq!(s.caret(), 9); // end of "xy" (clamped)
        key(&mut s, TextKey::Up, KeyModifiers::NONE);
        assert_eq!(s.caret(), 5); // preferred col 5 restored on "abcdef"
        key(&mut s, TextKey::Up, KeyModifiers::NONE);
        assert_eq!(s.caret(), 0);
        key(&mut s, TextKey::Down, KeyModifiers::NONE);
        assert_eq!(s.caret(), 7); // "xy" col 0
        key(&mut s, TextKey::End, KeyModifiers::NONE);
        assert_eq!(s.caret(), 9);
        key(&mut s, TextKey::Home, KeyModifiers::NONE);
        assert_eq!(s.caret(), 7);
        key(&mut s, TextKey::Down, KeyModifiers::NONE);
        key(&mut s, TextKey::Down, KeyModifiers::NONE);
        assert_eq!(s.caret(), s.text().len());
        key(&mut s, TextKey::Home, KeyModifiers::CTRL);
        assert_eq!(s.caret(), 0);
        key(&mut s, TextKey::End, KeyModifiers::CTRL);
        assert_eq!(s.caret(), s.text().len());
    }

    #[test]
    fn text_ctrl_word_jump() {
        let mut s = TextInputState::single_line("git commit --amend  now");
        key(&mut s, TextKey::Home, KeyModifiers::NONE);
        let mut stops = Vec::new();
        for _ in 0..6 {
            key(&mut s, TextKey::Right, KeyModifiers::CTRL);
            stops.push(s.caret());
        }
        assert_eq!(stops, vec![4, 11, 13, 20, 23, 23]);
        let mut back = Vec::new();
        for _ in 0..6 {
            key(&mut s, TextKey::Left, KeyModifiers::CTRL);
            back.push(s.caret());
        }
        assert_eq!(back, vec![20, 13, 11, 4, 0, 0]);

        // Ctrl+Backspace deletes the previous word.
        key(&mut s, TextKey::End, KeyModifiers::NONE);
        key(&mut s, TextKey::Backspace, KeyModifiers::CTRL);
        assert_eq!(s.text(), "git commit --amend  ");
    }

    #[test]
    fn text_shift_selection_and_select_all() {
        let mut s = TextInputState::single_line("hello world");
        key(&mut s, TextKey::Home, KeyModifiers::NONE);
        key(&mut s, TextKey::Right, KeyModifiers::SHIFT);
        key(&mut s, TextKey::Right, KeyModifiers::SHIFT);
        assert_eq!(s.selection(), Some(0..2));
        assert_eq!(s.selected_text(), Some("he"));
        key(&mut s, TextKey::Right, KeyModifiers::CTRL_SHIFT);
        assert_eq!(s.selected_text(), Some("hello "));
        key(&mut s, TextKey::Left, KeyModifiers::SHIFT);
        assert_eq!(s.selected_text(), Some("hello"));
        // Plain Right collapses to the selection end.
        key(&mut s, TextKey::Right, KeyModifiers::NONE);
        assert_eq!(s.selection(), None);
        assert_eq!(s.caret(), 5);
        // Shift+Home selects backwards; Left collapses to the start.
        key(&mut s, TextKey::Home, KeyModifiers::SHIFT);
        assert_eq!(s.selection(), Some(0..5));
        key(&mut s, TextKey::Left, KeyModifiers::NONE);
        assert_eq!(s.caret(), 0);
        assert!(!s.has_selection());

        assert_eq!(
            key(&mut s, TextKey::Char('a'), KeyModifiers::CTRL),
            TextInputOutcome::Handled
        );
        assert_eq!(s.selected_text(), Some("hello world"));
        // Typing replaces the selection.
        type_str(&mut s, "x");
        assert_eq!(s.text(), "x");
    }

    #[test]
    fn text_copy_cut_paste() {
        let mut cb = MemoryClipboard::default();
        let mut s = TextInputState::single_line("alpha beta");
        // Copy with no selection does nothing.
        s.handle_key(TextKey::Char('c'), KeyModifiers::CTRL, &mut cb);
        assert_eq!(cb.text, None);

        s.handle_key(TextKey::Left, KeyModifiers::CTRL_SHIFT, &mut cb);
        assert_eq!(s.selected_text(), Some("beta"));
        assert_eq!(
            s.handle_key(TextKey::Char('c'), KeyModifiers::CTRL, &mut cb),
            TextInputOutcome::Handled
        );
        assert_eq!(cb.text.as_deref(), Some("beta"));
        assert_eq!(s.text(), "alpha beta");

        assert_eq!(
            s.handle_key(TextKey::Char('x'), KeyModifiers::CTRL, &mut cb),
            TextInputOutcome::Edited
        );
        assert_eq!(s.text(), "alpha ");
        assert_eq!(cb.text.as_deref(), Some("beta"));

        s.handle_key(TextKey::Home, KeyModifiers::NONE, &mut cb);
        assert_eq!(
            s.handle_key(TextKey::Char('v'), KeyModifiers::CTRL, &mut cb),
            TextInputOutcome::Edited
        );
        assert_eq!(s.text(), "betaalpha ");
        assert_eq!(s.caret(), 4);

        // Single-line paste flattens newlines.
        cb.text = Some("a\r\nb\nc".to_string());
        s.handle_key(TextKey::End, KeyModifiers::NONE, &mut cb);
        s.handle_key(TextKey::Char('V'), KeyModifiers::CTRL, &mut cb);
        assert_eq!(s.text(), "betaalpha a b c");

        // Multi-line paste keeps them (normalized to \n).
        let mut m = TextInputState::multi_line("");
        cb.text = Some("one\r\ntwo".to_string());
        m.paste(&mut cb);
        assert_eq!(m.text(), "one\ntwo");
    }

    #[test]
    fn text_undo() {
        let mut cb = MemoryClipboard::default();
        let mut s = TextInputState::single_line("");
        assert!(!s.can_undo());
        type_str(&mut s, "hello world");
        s.handle_key(TextKey::Backspace, KeyModifiers::NONE, &mut cb);
        assert_eq!(s.text(), "hello worl");

        let undo = |s: &mut TextInputState, cb: &mut MemoryClipboard| {
            s.handle_key(TextKey::Char('z'), KeyModifiers::CTRL, cb)
        };
        assert_eq!(undo(&mut s, &mut cb), TextInputOutcome::Edited);
        assert_eq!(s.text(), "hello world");
        undo(&mut s, &mut cb);
        assert_eq!(s.text(), "hello ");
        undo(&mut s, &mut cb);
        assert_eq!(s.text(), "hello");
        undo(&mut s, &mut cb);
        assert_eq!(s.text(), "");
        assert_eq!(undo(&mut s, &mut cb), TextInputOutcome::Handled);

        // Undo restores the selection that a cut removed.
        s.set_text("cut me");
        s.select_all();
        s.cut(&mut cb);
        assert_eq!(s.text(), "");
        assert!(s.undo());
        assert_eq!(s.text(), "cut me");
        assert_eq!(s.selected_text(), Some("cut me"));
    }

    #[test]
    fn text_enter_and_escape() {
        let mut s = TextInputState::single_line("build");
        assert_eq!(
            key(&mut s, TextKey::Enter, KeyModifiers::NONE),
            TextInputOutcome::Commit("build".to_string())
        );
        assert_eq!(
            key(&mut s, TextKey::Escape, KeyModifiers::NONE),
            TextInputOutcome::Cancel
        );
        assert_eq!(
            key(&mut s, TextKey::Tab, KeyModifiers::NONE),
            TextInputOutcome::Ignored
        );
        assert_eq!(s.text(), "build");

        let mut m = TextInputState::multi_line("a");
        assert_eq!(
            key(&mut m, TextKey::Enter, KeyModifiers::NONE),
            TextInputOutcome::Edited
        );
        assert_eq!(m.text(), "a\n");
        assert_eq!(
            key(&mut m, TextKey::Enter, KeyModifiers::CTRL),
            TextInputOutcome::Commit("a\n".to_string())
        );
    }

    #[test]
    fn text_mouse_caret_placement_and_drag() {
        let mut s = TextInputState::single_line("abcdef");
        s.mouse_down(Point::new(0.0, 5.0), false, &M);
        assert_eq!(s.caret(), 0);
        s.mouse_up();
        s.mouse_down(Point::new(14.0, 5.0), false, &M);
        assert_eq!(s.caret(), 1); // left half of 'b'
        s.mouse_down(Point::new(16.0, 5.0), false, &M);
        assert_eq!(s.caret(), 2); // right half of 'b'
        assert!(!s.has_selection());
        assert!(s.mouse_drag(Point::new(41.0, 5.0), &M));
        assert_eq!(s.selected_text(), Some("cd"));
        s.mouse_up();
        assert!(!s.mouse_drag(Point::new(60.0, 5.0), &M));
        s.mouse_down(Point::new(500.0, 5.0), true, &M);
        assert_eq!(s.selected_text(), Some("cdef"));

        let mut m = TextInputState::multi_line("one\ntwo\nthree");
        m.mouse_down(Point::new(21.0, 25.0), false, &M);
        assert_eq!(m.caret(), 6); // "two" col 2
        m.mouse_down(Point::new(999.0, 999.0), false, &M);
        assert_eq!(m.caret(), m.text().len());
        m.mouse_down(Point::new(-5.0, -5.0), false, &M);
        assert_eq!(m.caret(), 0);
    }

    #[test]
    fn text_scroll_offset_follows_caret() {
        let mut s = TextInputState::single_line("0123456789012345678901234567890123456789");
        // 40 chars * 10 px = 400 px in a 100 px viewport; caret at end.
        s.ensure_caret_visible(100.0, 20.0, &M);
        assert!(approx(s.scroll_offset().x, 301.0));
        assert_eq!(s.caret_point(&M), Point::new(400.0, 0.0));
        // Clicking applies the scroll offset: viewport x=0 is content x=301.
        s.mouse_down(Point::new(0.0, 0.0), false, &M);
        assert_eq!(s.caret(), 30);
        key(&mut s, TextKey::Home, KeyModifiers::NONE);
        s.ensure_caret_visible(100.0, 20.0, &M);
        assert_eq!(s.scroll_offset(), Point::new(0.0, 0.0));
        // Shrinking content pulls the scroll back.
        s.set_scroll_offset(Point::new(300.0, 50.0));
        s.set_text("short");
        s.ensure_caret_visible(100.0, 20.0, &M);
        assert_eq!(s.scroll_offset(), Point::new(0.0, 0.0));

        let mut m = TextInputState::multi_line("1\n2\n3\n4\n5\n6\n7\n8\n9\n10");
        m.ensure_caret_visible(100.0, 60.0, &M);
        // 10 lines * 20 px; caret on the last line.
        assert_eq!(m.scroll_offset(), Point::new(0.0, 140.0));
        key(&mut m, TextKey::Home, KeyModifiers::CTRL);
        m.ensure_caret_visible(100.0, 60.0, &M);
        assert_eq!(m.scroll_offset(), Point::new(0.0, 0.0));
        let (w, h) = m.content_size(&M);
        assert!(approx(w, 20.0));
        assert!(approx(h, 200.0));
    }

    // ----- scroll ---------------------------------------------------------

    #[test]
    fn scroll_wheel_clamps() {
        let mut s = ScrollState::new(1000.0, 200.0);
        assert_eq!(s.max_offset(), 800.0);
        assert!(!s.wheel(120, 60.0)); // already at top
        assert_eq!(s.offset(), 0.0);
        assert!(s.wheel(-120, 60.0));
        assert_eq!(s.offset(), 60.0);
        assert!(s.wheel(-240, 60.0));
        assert_eq!(s.offset(), 180.0);
        s.wheel(-12_000, 60.0);
        assert_eq!(s.offset(), 800.0);
        assert!(!s.wheel(-120, 60.0));
        s.wheel(60, 60.0); // half notch (precision touchpad)
        assert_eq!(s.offset(), 770.0);

        // Shrinking content re-clamps.
        s.set_extent(500.0, 200.0);
        assert_eq!(s.offset(), 300.0);
        s.set_extent(100.0, 200.0);
        assert_eq!(s.offset(), 0.0);
        assert!(!s.can_scroll());
        assert!(!s.wheel(-120, 60.0));
    }

    #[test]
    fn scroll_into_view_and_visible_range() {
        let mut s = ScrollState::new(1000.0, 100.0);
        assert_eq!(s.visible_range(20.0, 50), 0..5);
        assert!(s.scroll_into_view(150.0, 20.0));
        assert_eq!(s.offset(), 70.0);
        assert_eq!(s.visible_range(20.0, 50), 3..9);
        assert!(!s.scroll_into_view(100.0, 20.0));
        assert!(s.scroll_into_view(10.0, 20.0));
        assert_eq!(s.offset(), 10.0);
        s.scroll_to(10_000.0);
        assert_eq!(s.visible_range(20.0, 50), 45..50);
    }

    #[test]
    fn scroll_thumb_geometry_and_drag() {
        let track = Rect::new(290.0, 0.0, 10.0, 200.0);
        let mut s = ScrollState::new(1000.0, 200.0);
        let thumb = s.thumb_rect(track).unwrap();
        assert_eq!(thumb, Rect::new(290.0, 0.0, 10.0, 40.0));

        s.scroll_to(800.0);
        assert_eq!(s.thumb_rect(track).unwrap().y, 160.0);
        s.scroll_to(0.0);

        // Pressing outside the thumb does not start a drag.
        assert!(!s.begin_thumb_drag(Point::new(295.0, 100.0), track));
        assert!(!s.drag_thumb(Point::new(295.0, 120.0), track));

        assert!(s.begin_thumb_drag(Point::new(295.0, 20.0), track));
        assert!(s.is_dragging());
        // 160 px of travel maps to 800 px of content: 1 px = 5 px.
        assert!(s.drag_thumb(Point::new(295.0, 60.0), track));
        assert_eq!(s.offset(), 200.0);
        assert_eq!(s.thumb_rect(track).unwrap().y, 40.0);
        s.drag_thumb(Point::new(295.0, 900.0), track);
        assert_eq!(s.offset(), 800.0);
        s.drag_thumb(Point::new(295.0, -900.0), track);
        assert_eq!(s.offset(), 0.0);
        s.end_thumb_drag();
        assert!(!s.is_dragging());
        assert!(!s.drag_thumb(Point::new(295.0, 60.0), track));

        // Minimum thumb size and no thumb when nothing scrolls.
        let big = ScrollState::new(100_000.0, 200.0);
        assert_eq!(big.thumb_rect(track).unwrap().height, 20.0);
        assert_eq!(ScrollState::new(100.0, 200.0).thumb_rect(track), None);
    }
}
