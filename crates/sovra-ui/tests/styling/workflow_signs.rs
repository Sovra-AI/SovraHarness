//! The signs a person presses, in the colours that reach the screen.
//!
//! The **+** once filled with purple under the mouse while its sign stayed grey: the
//! colours in the theme were right, and the one that was painted was not. So these
//! tests read what is painted. They move the mouse and press as a hand does, let the
//! window draw only when it asks to, and compare each sign with what lies under it.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, AssetSource, AtlasKey, AtlasTextureId, AtlasTile, Bounds, DevicePixels,
    ElementId, HeadlessAppContext, Hsla, InputEvent as _, MonochromeSprite, MouseButton,
    MouseDownEvent, MouseUpEvent, NoopTextSystem, Pixels, PlatformAtlas, PlatformHeadlessRenderer,
    Point, Quad, Rgba, ScaledPixels, Scene, SharedString, Size, TestAppContext, TileId, point, px,
};
use sovra_core::models::InterfaceScale;
use sovra_core::workflows::Edit;
use sovra_ui::design;

use super::workflow_board::{check_in, into_the_board, key, marked};
use super::workflow_building::{Desk, MODES, Model, SIZES, add, desk, notify, step, there, wait};
use super::workflow_sample::note;

const WIDE: (f32, f32, u16) = (1500., 940., 100);

/// What WCAG 1.4.3 asks of words, which a sign of a few thin lines needs too.
const READABLE: f32 = 4.5;

// ---------------------------------------------------------------------------
// A window that notes what it paints
// ---------------------------------------------------------------------------

/// Every picture there is, as one square. Which one it is does not matter here.
struct AnySign;

impl AssetSource for AnySign {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        let square: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M2 2h20v20H2z"/></svg>"#;
        let picture = Path::new(path)
            .extension()
            .is_some_and(|kind| kind == "svg");
        Ok(picture.then_some(Cow::Borrowed(square)))
    }

    fn list(&self, _: &str) -> gpui_kit::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// Where a picture would be kept for the graphics card.
#[derive(Default)]
struct Shelf(Mutex<HashMap<AtlasKey, AtlasTile>>);

impl PlatformAtlas for Shelf {
    fn get_or_insert_with<'a>(
        &self,
        key: AtlasKey,
        build: &mut dyn FnMut() -> gpui_kit::Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> gpui_kit::Result<Option<AtlasTile>> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tile) = kept.get(&key) {
            return Ok(Some(*tile));
        }
        let Some((size, _)) = build()? else {
            return Ok(None);
        };
        let tile = AtlasTile {
            texture_id: AtlasTextureId {
                index: 0,
                kind: key.texture_kind(),
            },
            tile_id: TileId(u32::try_from(kept.len())?),
            padding: 0,
            bounds: Bounds {
                origin: Point::default(),
                size,
            },
        };
        kept.insert(key, tile);
        Ok(Some(tile))
    }

    fn remove(&self, key: &AtlasKey) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }
}

#[derive(Default)]
struct Painted {
    fills: Vec<Quad>,
    signs: Vec<MonochromeSprite>,
}

/// Stands where the graphics card does, and notes what it is given.
struct Noting {
    painted: Rc<RefCell<Painted>>,
    shelf: Arc<Shelf>,
}

impl PlatformHeadlessRenderer for Noting {
    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        _: Size<DevicePixels>,
    ) -> gpui_kit::Result<image::RgbaImage> {
        *self.painted.borrow_mut() = Painted {
            fills: scene.quads.clone(),
            signs: scene.monochrome_sprites.clone(),
        };
        Ok(image::RgbaImage::new(1, 1))
    }

    fn render_scene(&mut self, _: &Scene, _: Size<DevicePixels>) -> gpui_kit::Result<()> {
        Ok(())
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.shelf.clone()
    }
}

/// A test's app whose windows note what they paint.
struct Eye {
    cx: TestAppContext,
    painted: Rc<RefCell<Painted>>,
    /// Closes the app when the test is over.
    _app: HeadlessAppContext,
}

impl Eye {
    fn opened() -> Self {
        let painted = Rc::<RefCell<Painted>>::default();
        let noted = painted.clone();
        let app = HeadlessAppContext::with_platform(
            Arc::new(NoopTextSystem::new()),
            Arc::new(AnySign),
            move || {
                Ok(Some(Box::new(Noting {
                    painted: noted.clone(),
                    shelf: Arc::default(),
                })))
            },
        );
        let mut cx = TestAppContext::single();
        cx.app = app.app.clone();
        cx.background_executor = app.background_executor.clone();
        cx.foreground_executor = app.foreground_executor.clone();
        cx.dispatcher = app
            .background_executor
            .dispatcher()
            .as_test()
            .unwrap()
            .clone();
        Self {
            cx,
            painted,
            _app: app,
        }
    }

    /// The sign in the part called `id`, and what lies under it, as they were last drawn.
    /// Nothing is drawn for this: a window that does not ask to be drawn again under the
    /// mouse shows its old colours to a person as well.
    fn sees(&mut self, desk: &Desk, id: &ElementId) -> Seen {
        let (part, scale, canvas) = self
            .cx
            .update_window(desk.window.into(), |_, window, cx| {
                window.render_to_image().unwrap();
                (
                    window.find(id.clone()).bounds(),
                    window.scale_factor(),
                    design::tokens(cx).board.canvas,
                )
            })
            .unwrap();
        let painted = self.painted.borrow();
        let on_screen = |bounds: Bounds<ScaledPixels>| bounds.map(|at| px(unscaled(at, scale)));
        let sign = painted
            .signs
            .iter()
            .filter(|sign| part.contains(&on_screen(sign.bounds).center()))
            .min_by(|a, b| a.bounds.origin.x.cmp(&b.bounds.origin.x))
            .unwrap_or_else(|| panic!("{id:?} has a sign in {part:?}"));
        let at = on_screen(sign.bounds).center();
        let mut under: Vec<&Quad> = painted
            .fills
            .iter()
            .filter(|fill| {
                fill.order <= sign.order
                    && on_screen(fill.bounds).contains(&at)
                    && on_screen(fill.content_mask.bounds).contains(&at)
            })
            .collect();
        under.sort_by_key(|fill| fill.order);
        // The soft light behind the board is a shade off the canvas, and no fill of a button.
        let ground = under
            .iter()
            .filter_map(|fill| fill.background.as_solid())
            .fold(canvas, Hsla::blend);
        Seen {
            ink: ground.blend(sign.color),
            ground,
        }
    }

    /// Does one thing with the mouse in the middle of `id`, and lets what follows happen.
    fn hand(&mut self, desk: &Desk, id: &ElementId, does: Hand) {
        self.cx
            .update_window(desk.window.into(), |_, window, cx| {
                let position = match does {
                    Hand::Away => point(px(1.), px(1.)),
                    Hand::Over | Hand::Down | Hand::Up => window.find(id.clone()).bounds().center(),
                };
                match does {
                    Hand::Over | Hand::Away => window.pointer_move(position, None, cx),
                    Hand::Down => {
                        window.dispatch_event(pressed(position).to_platform_input(), cx);
                    }
                    Hand::Up => {
                        window.dispatch_event(let_go(position).to_platform_input(), cx);
                    }
                }
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    /// Whatever the hand does, the sign of `id` can be read, and it fills under the mouse
    /// and while it is pressed.
    fn reads_well(&mut self, desk: &Desk, id: &ElementId, context: &str) {
        self.hand(desk, id, Hand::Away);
        let rest = self.sees(desk, id);
        rest.reads_well(&format!("{context} at rest"));
        self.hand(desk, id, Hand::Over);
        let over = self.sees(desk, id);
        over.reads_well(&format!("{context} under the mouse"));
        assert_ne!(rest.ground, over.ground, "{context} answers the mouse");
        self.hand(desk, id, Hand::Down);
        let down = self.sees(desk, id);
        down.reads_well(&format!("{context} while it is pressed"));
        assert_ne!(rest.ground, down.ground, "{context} answers the press");
    }

    fn closed(&mut self, desk: &Desk) {
        desk.with(&mut self.cx, |window, _| window.remove_window());
        self.cx
            .update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[derive(Clone, Copy)]
enum Hand {
    Over,
    Down,
    Up,
    Away,
}

fn pressed(position: Point<Pixels>) -> MouseDownEvent {
    MouseDownEvent {
        button: MouseButton::Left,
        position,
        click_count: 1,
        ..MouseDownEvent::default()
    }
}

fn let_go(position: Point<Pixels>) -> MouseUpEvent {
    MouseUpEvent {
        button: MouseButton::Left,
        position,
        click_count: 1,
        ..MouseUpEvent::default()
    }
}

fn unscaled(at: ScaledPixels, scale: f32) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a place in a window of a few thousand pixels"
    )]
    let at = f64::from(at) as f32;
    at / scale
}

#[derive(Debug, Clone, Copy)]
struct Seen {
    ink: Hsla,
    ground: Hsla,
}

impl Seen {
    fn reads_well(self, context: &str) {
        let luminance = |shade: Hsla| {
            let shade = Rgba::from(shade);
            let linear = |v: f32| {
                if v <= 0.040_45 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(shade.r) + 0.7152 * linear(shade.g) + 0.0722 * linear(shade.b)
        };
        let (ink, ground) = (luminance(self.ink), luminance(self.ground));
        let ratio = (ink.max(ground) + 0.05) / (ink.min(ground) + 0.05);
        assert!(ratio >= READABLE, "{context}: {ratio:.1} to 1, {self:?}");
    }
}

fn plus(place: &str) -> ElementId {
    ElementId::Name(format!("workflow-add-{place}").into())
}

// ---------------------------------------------------------------------------
// The signs
// ---------------------------------------------------------------------------

/// The **+** between two steps, where two paths meet and on a path with nothing on it.
#[test]
fn the_plus_can_be_read_whatever_is_done_with_it() {
    for mode in MODES {
        let mut eye = Eye::opened();
        let desk = desk(&mut eye.cx, WIDE, mode);
        desk.open(&mut eye.cx, &check_in());
        for place in ["top-1", "top-3", "which-no-0"] {
            let (id, context) = (plus(place), format!("{mode:?}: + at {place}"));
            eye.reads_well(&desk, &id, &context);
            eye.hand(&desk, &id, Hand::Up);
            desk.with(&mut eye.cx, |window, _| {
                assert!(there(window, "workflow-picker"), "{context} opens its list");
            });
            eye.sees(&desk, &id)
                .reads_well(&format!("{context} while its list is open"));
            eye.hand(&desk, &id, Hand::Away);
            eye.sees(&desk, &id).reads_well(&format!(
                "{context} while its list is open, without the mouse"
            ));
            key(&desk, &mut eye.cx, "escape");
        }
        // Where the keyboard can stand on it.
        desk.with(&mut eye.cx, into_the_board);
        key(&desk, &mut eye.cx, "end");
        let mut stood_on = Vec::new();
        for _ in 0..8 {
            let on = desk.with(&mut eye.cx, |window, _| marked(window));
            if on.starts_with("workflow-add-") {
                let id = ElementId::Name(on.clone().into());
                eye.sees(&desk, &id)
                    .reads_well(&format!("{mode:?}: {on} with the keyboard on it"));
                stood_on.push(on);
            }
            key(&desk, &mut eye.cx, "up");
        }
        stood_on.dedup();
        assert_eq!(
            stood_on,
            [
                "workflow-add-top-3",
                "workflow-add-which-no-0",
                "workflow-add-which-yes-1"
            ],
            "{mode:?}"
        );
        eye.closed(&desk);
    }
}

/// The mouse rests, and the board changes under it: the helper added a step, or a question
/// came over the board. Nothing told the **+** of the mouse, and it is under it all the same.
#[test]
fn a_plus_that_comes_under_a_resting_mouse_can_be_read() {
    for mode in MODES {
        let mut eye = Eye::opened();
        let desk = desk(&mut eye.cx, WIDE, mode);
        let steps = [add(0, notify("tell")), add(1, wait("pause"))];
        let mut model = Model::new("w1", "Morning summary", &steps);
        desk.open(&mut eye.cx, &model);
        let id = plus("top-1");
        let there_later = desk.with(&mut eye.cx, |window, _| {
            window.find(id.clone()).bounds().center()
        });
        let nothing = ["tell", "pause"].map(|name| Edit::RemoveStep { step: step(name) });
        desk.tell(&mut eye.cx, model.edit(&nothing));
        desk.with(&mut eye.cx, |window, cx| {
            assert!(!there(window, id.clone()), "{mode:?}: the + went");
            window.pointer_move(there_later, None, cx);
        });
        desk.tell(&mut eye.cx, model.edit(&steps));
        desk.with(&mut eye.cx, |window, _| {
            let plus = window.find(id.clone()).bounds();
            assert!(
                plus.contains(&there_later),
                "{mode:?}: it is back: {plus:?}"
            );
        });
        let lit = desk.with(&mut eye.cx, |_, cx| design::tokens(cx).board.accent_fill);
        let seen = eye.sees(&desk, &id);
        assert_eq!(seen.ground, lit, "{mode:?}: it is under the mouse");
        seen.reads_well(&format!("{mode:?}: + that came under the mouse"));
        eye.closed(&desk);
    }
}

/// **Run** beside a workflow in the list of them.
#[test]
fn run_in_the_list_can_be_read_whatever_is_done_with_it() {
    for mode in MODES {
        let mut eye = Eye::opened();
        let desk = desk(&mut eye.cx, WIDE, mode);
        let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
        model.turned_on();
        desk.list(&mut eye.cx, vec![model.row()]);
        let run = ElementId::from(("workflows-row-run", 0_usize));
        for _ in 0..80 {
            let on = desk.with(&mut eye.cx, |window, cx| {
                window.press("tab", cx);
                window.render_frame(cx);
                window.find(run.clone()).focused() == Some(true)
            });
            if on {
                break;
            }
        }
        desk.with(&mut eye.cx, |window, _| {
            assert_eq!(window.find(run.clone()).focused(), Some(true));
        });
        eye.sees(&desk, &run)
            .reads_well(&format!("{mode:?}: Run with the keyboard on it"));
        eye.reads_well(&desk, &run, &format!("{mode:?}: Run"));
        eye.closed(&desk);
    }
}

/// The arrow that leads down words which go on.
#[test]
fn the_arrow_down_the_words_can_be_read_whatever_is_done_with_it() {
    for mode in MODES {
        let mut eye = Eye::opened();
        let desk = desk(&mut eye.cx, SIZES[2], mode);
        let mut model = Model::new("w1", "Morning summary", &[add(0, notify("tell"))]);
        model.turned_on();
        desk.open(&mut eye.cx, &model);
        let waits = model.proposed(vec![add(0, note("keep", "Today", "All is well"))]);
        desk.tell(&mut eye.cx, waits);
        eye.reads_well(
            &desk,
            &"workflow-proposal-words-more".into(),
            &format!("{mode:?}: the arrow"),
        );
        eye.closed(&desk);
    }
}

/// The check itself: a grey sign on the purple is not read well.
#[test]
#[should_panic(expected = "to 1")]
fn a_grey_sign_on_the_purple_is_noticed() {
    let mut eye = Eye::opened();
    let desk = desk(&mut eye.cx, WIDE, ThemeMode::Light);
    let (ink, ground) = desk.with(&mut eye.cx, |_, cx| {
        let t = design::tokens(cx);
        (t.text_secondary, t.board.accent_fill)
    });
    Seen { ink, ground }.reads_well("grey on purple");
}
