// SPDX-License-Identifier: BUSL-1.1
//! A library with a contract of its own, `screen.contract`, and both sides of it. It is written
//! as if it ran alone, and does not know what includes it.

contracts_behaviors::include_contract!(screen);

use contracts_behaviors::typed::{End, Given, Next, stock};
use contracts_behaviors::{Refusal, Session, Window};
use screen::{Press, Pressed, Refused, See, Still, Tile, input, light, picture};
use tokio::sync::mpsc;

/// What a side's behaviors saw, in order.
pub type Seen = mpsc::UnboundedSender<String>;

/// The shown side: a display `n` has `n` tiles, and a key past 100 is refused.
pub fn shown(seen: &Seen) -> screen::shown::Bindings<u64, (), u64> {
    let (released, ended) = (seen.clone(), seen.clone());
    screen::shown::Bindings {
        input: input::Shown::new(input::ShownSources {
            context: |press| press.code,
            pressing: |_, press| {
                stock::once(async move {
                    if press.code > 100 {
                        let reason = format!("no key {}", press.code);
                        input::Pressing::Refused(Refused { reason })
                    } else {
                        Pressed.into()
                    }
                })
            },
        })
        .in_order()
        .on_release(move |code, _| {
            let _ = released.send(format!("released {code}"));
            async {}
        }),
        light: light::Shown::new(light::ShownSources {
            context: Given::<()>::new(),
            dimming: |_, first| {
                stock::list(
                    (0..first.to).rev().map(|to| screen::Dimmed { to }.into()),
                    light::Dimming::Dark,
                )
            },
        }),
        picture: picture::Shown::new(picture::ShownSources {
            context: |see| see.display,
            showing: |display, _| {
                let tiles = (0..*display).map(|at| {
                    let data = vec![at as u8; 3];
                    Tile { at, data }.into()
                });
                stock::list(tiles, Still.into())
            },
        })
        .on_end(move |display, end| {
            let _ = ended.send(format!("display {display} {end}"));
            async {}
        }),
    }
}

/// The viewer's side, whose pictures and presses a [`Viewer`] opens and awaits.
pub fn viewer(seen: &Seen) -> screen::viewer::Bindings<(), (), ()> {
    let (dimmed, settled) = (seen.clone(), seen.clone());
    screen::viewer::Bindings {
        input: input::Viewer::new(input::ViewerSources {
            context: Given::<()>::new(),
            holding: |_, _| stock::once(async { input::Holding::Release }),
        }),
        light: light::Viewer::new()
            .window_dimmed(Window::newest(), move |_, last| {
                let _ = dimmed.send(format!("dimmed to {}", last[0].to));
                async {}
            })
            .on_settled(move |_| {
                let _ = settled.send("light settled".to_owned());
                async {}
            }),
        picture: picture::Viewer::new(),
    }
}

/// Sees displays and presses keys. It has what opens conversations, and not the side.
pub struct Viewer<S: Session>(screen::viewer::Kinds<S>);

impl<S: Session> Viewer<S> {
    /// Over a side that runs [`viewer`]'s bindings.
    pub fn new(kinds: screen::viewer::Kinds<S>) -> Self {
        Self(kinds)
    }

    /// Where each of a display's tiles is, and how the picture ended.
    pub async fn see(&self, display: u64) -> Result<(Vec<u64>, End), Refusal> {
        let mut picture = self.0.picture.open_awaited(See { display }, ())?;
        let mut tiles = Vec::new();
        loop {
            match picture.next().await {
                Next::Received(picture::Received::Tile(tile)) => tiles.push(tile.at),
                Next::Received(picture::Received::Still) => {}
                Next::End(end) => return Ok((tiles, end)),
            }
        }
    }

    /// Presses and releases a key, waiting for room, or says why not.
    pub async fn press(&self, code: u64) -> Result<(), String> {
        let press = self
            .0
            .input
            .open_awaited_when_room(Press { code }, ())
            .await;
        match press.expect("the session goes on").next().await {
            Next::Received(input::Received::Pressed) => Ok(()),
            Next::Received(input::Received::Refused(refused)) => Err(refused.reason),
            Next::End(end) => Err(end.to_string()),
        }
    }

    /// Looks at a display's first tile, and cancels the picture.
    pub async fn glance(&self, display: u64, reason: &str) -> Result<(), Refusal> {
        let mut picture = self.0.picture.open_awaited(See { display }, ())?;
        let _ = picture.next().await;
        self.0.cancel(picture.id(), reason)
    }
}

/// Dims the light from `from`, on the shown side.
pub fn dim<S: Session>(kinds: &screen::shown::Kinds<S>, from: u64) -> Result<(), Refusal> {
    kinds.light.open(screen::Dimmed { to: from }, ()).map(drop)
}
