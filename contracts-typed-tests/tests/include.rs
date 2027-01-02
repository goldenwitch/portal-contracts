// SPDX-License-Identifier: BUSL-1.1
//! A contract that includes another: a library's bindings run beside an application's own, over one
//! session, and alone, and in two applications that number its sides differently.

use contracts_behaviors::testing::{idle, lose, sides_as, within};
use contracts_behaviors::typed::{End, Next, stock};
use contracts_portal::memory::Memory;
use contracts_recorder_tests::{Recorder, keeper, recorder, teller};
use contracts_screen_tests::{Seen, Viewer, dim, screen, shown, viewer};
use contracts_typed_tests::kiosk::{self, Wiped, clean};
use contracts_typed_tests::rescue::{self, Press, Pressed, input};
use contracts_typed_tests::surfaces::{self, Told, ask};
use tokio::sync::mpsc;

/// What was seen since the last look, once no task can go on.
async fn news_of(seen: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
    idle().await;
    let mut news = Vec::new();
    while let Ok(one) = seen.try_recv() {
        news.push(one);
    }
    news.sort();
    news
}

/// Everything the library does, as the applications that include it see it.
async fn exercised(
    viewer: &Viewer<Memory>,
    shown: &screen::shown::Kinds<Memory>,
    seen: &mut mpsc::UnboundedReceiver<String>,
) {
    // Paced, awaited, with a context from the opening.
    let (tiles, end) = within(viewer.see(5)).await.expect("opened");
    assert_eq!((tiles, end), (vec![0, 1, 2, 3, 4], End::Finished));
    assert_eq!(news_of(seen).await, ["display 5 finished"]);
    // Both sides' sources, and the refusal's own words.
    assert_eq!(within(viewer.press(7)).await, Ok(()));
    assert_eq!(
        within(viewer.press(101)).await,
        Err("no key 101".to_owned())
    );
    assert_eq!(news_of(seen).await, ["released 7"]);
    // A cancellation, by its conversation's number in the session.
    within(viewer.glance(9, "seen enough"))
        .await
        .expect("cancelled");
    assert_eq!(
        news_of(seen).await,
        ["display 9 cancelled by the peer: seen enough"]
    );
    // Opened by the other side, to a window.
    dim(shown, 3).expect("opened");
    let light = news_of(seen).await;
    assert!(light.contains(&"dimmed to 0".to_owned()), "{light:?}");
    assert!(light.contains(&"light settled".to_owned()), "{light:?}");
}

/// The rescue application's sides over one session, each with the library's bindings beside its
/// own, whose names are the library's too.
async fn rescue(
    seen: &Seen,
) -> (
    rescue::desk::Running<Memory>,
    rescue::machine::Running<Memory>,
    Memory,
) {
    let (desk, machine, session) = sides_as(&rescue::contract(), rescue::desk::SIDE)
        .await
        .expect("both sides");
    let desk = rescue::desk::Bindings {
        input: input::Desk::new(),
        remote: viewer(seen),
    }
    .run(desk)
    .expect("the desk's bindings");
    let machine = rescue::machine::Bindings {
        input: input::Machine::new(input::MachineSources {
            context: |_| (),
            pressing: |_, press: Press| {
                let at = press.line.len() as u64;
                stock::once(async move { Pressed { at }.into() })
            },
        }),
        remote: shown(seen),
    }
    .run(machine)
    .expect("the machine's bindings");
    (desk, machine, session)
}

#[tokio::test(start_paused = true)]
async fn a_library_runs_alone() {
    let (seen, mut news) = mpsc::unbounded_channel();
    let (one, other, _session) = sides_as(&screen::contract(), screen::viewer::SIDE)
        .await
        .expect("both sides");
    let looking = viewer(&seen).run(one).expect("the viewer's bindings");
    let showing = shown(&seen).run(other).expect("the shown side's bindings");
    exercised(&Viewer::new(looking.kinds()), &showing.kinds(), &mut news).await;
}

#[tokio::test(start_paused = true)]
async fn a_library_runs_beside_an_application_with_the_same_names() {
    let (seen, mut news) = mpsc::unbounded_channel();
    let (desk, machine, _session) = rescue(&seen).await;
    exercised(
        &Viewer::new(desk.remote.clone()),
        &machine.remote.clone(),
        &mut news,
    )
    .await;
    // The application's own `input` and `Press` are its own.
    let line = "ls".to_owned();
    let mut typed = desk.input.open_awaited(Press { line }, ()).expect("opened");
    assert_eq!(
        within(typed.next()).await,
        Next::Received(input::Received::Pressed(Pressed { at: 2 }))
    );
    // At its own limit, which the library's `input` does not count towards.
    let line = String::new();
    assert_eq!(
        within(Viewer::new(desk.remote.clone()).press(1)).await,
        Ok(())
    );
    within(desk.input.open_when_room(Press { line }, ()))
        .await
        .expect("opened");
    // The application closes the side, with the library's part of it.
    desk.close();
    machine.close();
    within(desk.finished()).await;
    let refused = Viewer::new(desk.remote.clone()).see(1).await;
    assert!(refused.is_err(), "{refused:?}");
}

#[tokio::test(start_paused = true)]
async fn a_library_runs_in_one_that_another_includes_with_its_sides_exchanged() {
    // Alone, the viewer is side 1. The kiosk's `Aired` puts it at side 0.
    assert_ne!(kiosk::desk::SIDE, recorder::keeper::SIDE);
    assert_ne!(kiosk::desk::SIDE, screen::viewer::SIDE);
    let (seen, mut news) = mpsc::unbounded_channel();
    let (desk, panel, session) = sides_as(&kiosk::contract(), kiosk::desk::SIDE)
        .await
        .expect("both sides");
    let desk = kiosk::desk::Bindings {
        clean: clean::Desk::<()>::new(),
        tools: keeper(&seen),
    }
    .run(desk)
    .expect("the desk's bindings");
    let panel = kiosk::panel::Bindings {
        clean: clean::Panel::new(clean::PanelSources {
            context: |_| (),
            wiping: |_, _| stock::once(async { Wiped.into() }),
        }),
        tools: teller(&seen),
    }
    .run(panel)
    .expect("the panel's bindings");

    let recorder = Recorder::new(desk.tools.clone());
    assert_eq!(within(recorder.keep("four")).await, Ok(4));
    exercised(&recorder.viewer, &panel.tools.screen.clone(), &mut news).await;

    // A session lost ends the library's conversations as it ends the application's.
    let see = screen::See { display: 9 };
    let mut picture = (desk.tools.screen.picture)
        .open_awaited(see, ())
        .expect("opened");
    lose(&session);
    while let Next::Received(_) = within(picture.next()).await {}
    assert_eq!(within(picture.next()).await, Next::End(End::Lost));
}

#[tokio::test(start_paused = true)]
async fn an_application_holds_the_library_to_its_limits() {
    let (seen, _news) = mpsc::unbounded_channel();
    let (desk, _machine, _session) = rescue(&seen).await;
    let see = || screen::See { display: 1 };
    let _one = desk.remote.picture.open_awaited(see(), ()).expect("one");
    let _two = desk.remote.picture.open_awaited(see(), ()).expect("two");
    let third = desk.remote.picture.open_awaited(see(), ()).map(drop);
    assert_eq!(
        third,
        Err(contracts_behaviors::Refusal::AtLimit(
            "remote.picture".to_owned()
        ))
    );
}

#[tokio::test(start_paused = true)]
async fn one_library_is_in_two_of_an_applications_contracts_with_either_side() {
    let (seen, mut news) = mpsc::unbounded_channel();
    // The desk views the machine over one session, and is viewed by a surface over another.
    let (desk, _machine, _session) = rescue(&seen).await;
    let (surface, passing, _other) = sides_as(&surfaces::contract(), surfaces::surface::SIDE)
        .await
        .expect("both sides");
    let surface = surfaces::surface::Bindings {
        ask: ask::Surface::<()>::new(),
        remote: viewer(&seen),
    }
    .run(surface)
    .expect("the surface's bindings");
    let passing = surfaces::desk::Bindings {
        ask: ask::Desk::new(ask::DeskSources {
            context: |_| (),
            asking: |_, _| stock::once(async { Told.into() }),
        }),
        remote: shown(&seen),
    }
    .run(passing)
    .expect("the desk's bindings");
    let (tiles, _) = within(Viewer::new(desk.remote.clone()).see(2))
        .await
        .expect("opened");
    assert_eq!(tiles, [0, 1]);
    assert_eq!(news_of(&mut news).await, ["display 2 finished"]);
    let viewer = Viewer::new(surface.remote.clone());
    exercised(&viewer, &passing.remote.clone(), &mut news).await;
}
