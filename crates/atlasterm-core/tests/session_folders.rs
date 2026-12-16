//! Acceptance tests for `SessionModel::set_default_folder` and
//! `SessionModel::reconcile_tabs_by_folder` (spec E.15–E.16, criterion 6).
//!
//! Run with `cargo test -p atlasterm-core session::`.

mod session {
    mod folders {
        use atlasterm_core::session::{GridOrientation, PaneShellSpec, SessionModel};

        fn section_id_by_root(model: &SessionModel, root: &str) -> String {
            model
                .session()
                .workspaces
                .iter()
                .find(|w| w.root.eq_ignore_ascii_case(root))
                .unwrap_or_else(|| panic!("section rooted at {root}"))
                .id
                .clone()
        }

        fn section_of_tab(model: &SessionModel, tab_id: &str) -> String {
            model
                .session()
                .workspaces
                .iter()
                .find(|w| w.tabs.iter().any(|t| t.id == tab_id))
                .unwrap_or_else(|| panic!("tab {tab_id} exists"))
                .id
                .clone()
        }

        #[test]
        fn set_default_folder_is_used_by_create_section() {
            let mut model = SessionModel::with_noop_probe(r"C:\Users\t");
            assert!(model.set_default_folder("D:/projects/new/"));
            assert_eq!(
                model.session().default_folder.as_deref(),
                Some(r"D:\projects\new")
            );
            let created = model.create_section("Fresh", None).created_id.unwrap();
            let ws = model
                .session()
                .workspaces
                .iter()
                .find(|w| w.id == created)
                .unwrap();
            assert_eq!(ws.root, r"D:\projects\new");
        }

        /// Sections: A = `C:\work`, B = `C:\work\proj`, C = `D:\other`.
        /// Tabs in C: T1 cwd `c:/Work/proj/src`, T2 cwd `C:\work2`, G a grid tab
        /// whose only pane is in `C:\work\proj`.
        struct Fixture {
            model: SessionModel,
            a: String,
            b: String,
            c: String,
            t1: String,
            t2: String,
            grid: String,
        }

        fn fixture() -> Fixture {
            let mut model = SessionModel::with_noop_probe(r"C:\work");
            let a = section_id_by_root(&model, r"C:\work");
            let b = model
                .create_section("proj", Some(r"C:\work\proj"))
                .created_id
                .unwrap();
            let c = model
                .create_section("other", Some(r"D:\other"))
                .created_id
                .unwrap();

            let grid = model
                .set_layout(2, GridOrientation::Horizontal, Some(&c))
                .created_id
                .unwrap();
            let filled = model.create_pane_in_slot(
                &grid,
                0,
                Some(r"C:\work\proj"),
                PaneShellSpec::default(),
            );
            assert!(filled.changed, "grid slot filled");

            let t2 = model
                .add_tab(Some(&c), Some(r"C:\work2"), PaneShellSpec::default())
                .created_id
                .unwrap();
            let t1 = model
                .add_tab(Some(&c), Some("c:/Work/proj/src"), PaneShellSpec::default())
                .created_id
                .unwrap();
            Fixture {
                model,
                a,
                b,
                c,
                t1,
                t2,
                grid,
            }
        }

        #[test]
        fn moves_single_pane_tab_to_longest_matching_root() {
            let mut f = fixture();
            let moves = f.model.reconcile_tabs_by_folder();
            assert_eq!(moves.len(), 1, "only T1 moves");
            assert_eq!(moves[0].tab_id, f.t1);
            assert_eq!(moves[0].from, f.c);
            assert_eq!(moves[0].to, f.b);
            assert_eq!(section_of_tab(&f.model, &f.t1), f.b);
            assert_ne!(section_of_tab(&f.model, &f.t1), f.a);
        }

        #[test]
        fn sibling_prefix_folder_stays_put() {
            let mut f = fixture();
            let _ = f.model.reconcile_tabs_by_folder();
            assert_eq!(
                section_of_tab(&f.model, &f.t2),
                f.c,
                r"C:\work2 is not under C:\work"
            );
        }

        #[test]
        fn never_moves_grid_tab_or_creates_sections() {
            let mut f = fixture();
            let before = f.model.session().workspaces.len();
            let _ = f.model.reconcile_tabs_by_folder();
            assert_eq!(f.model.session().workspaces.len(), before);
            assert_eq!(section_of_tab(&f.model, &f.grid), f.c);
        }

        #[test]
        fn tab_already_in_its_section_stays() {
            let mut f = fixture();
            let starter = f
                .model
                .session()
                .workspaces
                .iter()
                .find(|w| w.id == f.a)
                .unwrap()
                .tabs[0]
                .id
                .clone();
            let _ = f.model.reconcile_tabs_by_folder();
            assert_eq!(section_of_tab(&f.model, &starter), f.a);
        }

        #[test]
        fn second_call_is_empty() {
            let mut f = fixture();
            assert!(!f.model.reconcile_tabs_by_folder().is_empty());
            assert!(f.model.reconcile_tabs_by_folder().is_empty());
        }

        #[test]
        fn no_matching_section_means_no_move() {
            let mut model = SessionModel::with_noop_probe(r"C:\work");
            let a = section_id_by_root(&model, r"C:\work");
            let t = model
                .add_tab(Some(&a), Some(r"E:\elsewhere"), PaneShellSpec::default())
                .created_id
                .unwrap();
            assert!(model.reconcile_tabs_by_folder().is_empty());
            assert_eq!(section_of_tab(&model, &t), a);
        }
    }
}
