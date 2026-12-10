//! Layout tests (PLAN.md §13 Agent 1: layout).

use super::*;

/// Test device with all bytes `n`.
fn dev(n: u8) -> DeviceId {
    DeviceId([n; 32])
}

/// Full-HD monitor at the device's local origin.
fn fhd() -> Rect {
    Rect::new(0.0, 0.0, 1920.0, 1080.0)
}

/// Layout entry with explicit origin.
fn at(device: DeviceId, x: f64, y: f64, monitors: Vec<Rect>) -> DeviceScreens {
    DeviceScreens {
        device,
        origin: Point::new(x, y),
        monitors,
    }
}

/// Layout from entries, version 0.
fn layout(devices: Vec<DeviceScreens>) -> Layout {
    Layout {
        version: 0,
        devices,
    }
}

#[test]
fn validate_accepts_touching_and_rejects_overlap() {
    let ok = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(dev(2), 1920.0, 0.0, vec![fhd()]),
    ]);
    assert_eq!(ok.validate(), Ok(()));

    let bad = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(dev(2), 1919.0, 0.0, vec![fhd()]),
    ]);
    assert_eq!(bad.validate(), Err(LayoutError::Overlap(dev(1), dev(2))));
}

#[test]
fn validate_rejects_non_finite_numbers() {
    let nan_origin = layout(vec![at(dev(1), f64::NAN, 0.0, vec![fhd()])]);
    assert_eq!(nan_origin.validate(), Err(LayoutError::NonFinite(dev(1))));

    let inf_monitor = layout(vec![at(
        dev(1),
        0.0,
        0.0,
        vec![Rect::new(0.0, 0.0, f64::INFINITY, 10.0)],
    )]);
    assert_eq!(inf_monitor.validate(), Err(LayoutError::NonFinite(dev(1))));
}

#[test]
fn validate_rejects_duplicates_and_empty_monitors() {
    let dup = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(dev(1), 5000.0, 0.0, vec![fhd()]),
    ]);
    assert_eq!(dup.validate(), Err(LayoutError::DuplicateDevice(dev(1))));

    let empty = layout(vec![at(
        dev(1),
        0.0,
        0.0,
        vec![Rect::new(0.0, 0.0, 0.0, 10.0)],
    )]);
    assert_eq!(empty.validate(), Err(LayoutError::EmptyMonitor(dev(1))));
}

#[test]
fn resolve_and_to_canvas_round_trip() {
    let l = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(
            dev(2),
            1920.0,
            200.0,
            vec![fhd(), Rect::new(1920.0, 0.0, 1280.0, 1024.0)],
        ),
    ]);
    for canvas in [
        Point::new(10.0, 10.0),
        Point::new(1920.0, 200.0),
        Point::new(4000.0, 300.5),
    ] {
        let (device, local) = l.resolve(canvas).expect("on a monitor");
        assert_eq!(l.to_canvas(device, local), Some(canvas));
    }
    assert_eq!(
        l.resolve(Point::new(1920.0 + 1920.0 + 5.0, 210.0)),
        Some((dev(2), Point::new(1925.0, 10.0)))
    );
    // Gap below device 1 / left of device 2's offset, and far away.
    assert_eq!(l.resolve(Point::new(100.0, 1080.0)), None);
    assert_eq!(l.resolve(Point::new(-1.0, 0.0)), None);
    assert_eq!(l.to_canvas(dev(9), Point::new(0.0, 0.0)), None);
}

#[test]
fn barriers_side_by_side() {
    let l = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(dev(2), 1920.0, 0.0, vec![fhd()]),
    ]);
    assert_eq!(
        l.barriers(dev(1)),
        vec![Barrier {
            id: 1,
            side: Edge::Right,
            start: Point::new(1920.0, 0.0),
            end: Point::new(1920.0, 1080.0),
        }]
    );
    assert_eq!(
        l.barriers(dev(2)),
        vec![Barrier {
            id: 1,
            side: Edge::Left,
            start: Point::new(0.0, 0.0),
            end: Point::new(0.0, 1080.0),
        }]
    );
}

#[test]
fn barriers_offset_partial_overlap() {
    let l = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(
            dev(2),
            1920.0,
            500.0,
            vec![Rect::new(0.0, 0.0, 1280.0, 1024.0)],
        ),
    ]);
    let a = l.barriers(dev(1));
    assert_eq!(a.len(), 1);
    assert_eq!(
        (a[0].side, a[0].start, a[0].end),
        (
            Edge::Right,
            Point::new(1920.0, 500.0),
            Point::new(1920.0, 1080.0)
        )
    );
    let b = l.barriers(dev(2));
    assert_eq!(b.len(), 1);
    assert_eq!(
        (b[0].side, b[0].start, b[0].end),
        (Edge::Left, Point::new(0.0, 0.0), Point::new(0.0, 580.0))
    );
}

#[test]
fn barriers_stacked() {
    let l = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(dev(2), 0.0, 1080.0, vec![fhd()]),
    ]);
    let a = l.barriers(dev(1));
    assert_eq!(
        (a.len(), a[0].side, a[0].start, a[0].end),
        (
            1,
            Edge::Bottom,
            Point::new(0.0, 1080.0),
            Point::new(1920.0, 1080.0)
        )
    );
    let b = l.barriers(dev(2));
    assert_eq!(
        (b.len(), b[0].side, b[0].start, b[0].end),
        (1, Edge::Top, Point::new(0.0, 0.0), Point::new(1920.0, 0.0))
    );
}

#[test]
fn barriers_need_touching_within_two_px() {
    let near = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(dev(2), 1922.0, 0.0, vec![fhd()]),
    ]);
    assert_eq!(near.barriers(dev(1)).len(), 1);

    let far = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(dev(2), 1930.0, 0.0, vec![fhd()]),
    ]);
    assert_eq!(far.barriers(dev(1)), []);

    // Corner contact only: no segment of positive length.
    let corner = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(dev(2), 1920.0, 1080.0, vec![fhd()]),
    ]);
    assert_eq!(corner.barriers(dev(1)), []);
    assert_eq!(corner.barriers(dev(9)), []);
}

#[test]
fn place_new_goes_right_of_rightmost_top_aligned() {
    let mut l = Layout::default();
    l.place_new(dev(1), vec![fhd()]);
    assert_eq!(l.screens(dev(1)).unwrap().origin, Point::new(0.0, 0.0));
    assert_eq!(l.version, 1);

    l.move_device(dev(1), Point::new(0.0, 300.0)).unwrap();
    // Local monitors starting at (100, 50): the device's top-left lands next to dev(1).
    l.place_new(dev(2), vec![Rect::new(100.0, 50.0, 800.0, 600.0)]);
    assert_eq!(l.screens(dev(2)).unwrap().origin, Point::new(1820.0, 250.0));
    assert_eq!(
        l.to_canvas(dev(2), Point::new(100.0, 50.0)),
        Some(Point::new(1920.0, 300.0))
    );
    assert_eq!(l.version, 3);
    assert_eq!(l.validate(), Ok(()));
}

#[test]
fn update_monitors_keeps_origin_unless_it_would_overlap() {
    let mut l = Layout::default();
    l.place_new(dev(1), vec![fhd()]);
    l.place_new(dev(2), vec![fhd()]);
    l.place_new(dev(3), vec![fhd()]);
    l.update_monitors(dev(3), vec![Rect::new(0.0, 0.0, 2560.0, 1440.0)]);
    assert_eq!(l.screens(dev(3)).unwrap().origin, Point::new(3840.0, 0.0));
    assert_eq!(l.version, 4);

    // dev(1) grows into dev(2): re-placed right of the right-most device.
    l.update_monitors(dev(1), vec![Rect::new(0.0, 0.0, 3000.0, 1080.0)]);
    assert_eq!(l.screens(dev(1)).unwrap().origin, Point::new(6400.0, 0.0));
    assert_eq!(l.validate(), Ok(()));
    assert_eq!(l.version, 5);
}

#[test]
fn move_device_rejects_overlap_and_bumps_version() {
    let mut l = Layout::default();
    l.place_new(dev(1), vec![fhd()]);
    l.place_new(dev(2), vec![fhd()]);
    let before = l.clone();
    assert_eq!(
        l.move_device(dev(2), Point::new(100.0, 100.0)),
        Err(LayoutError::Overlap(dev(2), dev(1)))
    );
    assert_eq!(l, before);
    assert_eq!(
        l.move_device(dev(9), Point::new(0.0, 0.0)),
        Err(LayoutError::UnknownDevice(dev(9)))
    );
    assert_eq!(
        l.move_device(dev(2), Point::new(f64::NAN, 0.0)),
        Err(LayoutError::NonFinite(dev(2)))
    );
    l.move_device(dev(2), Point::new(0.0, 1080.0)).unwrap();
    assert_eq!(l.version, before.version + 1);
    assert_eq!(l.screens(dev(2)).unwrap().origin, Point::new(0.0, 1080.0));
}

#[test]
fn remove_bumps_version_only_when_present() {
    let mut l = Layout::default();
    l.place_new(dev(1), vec![fhd()]);
    l.remove(dev(9));
    assert_eq!(l.version, 1);
    l.remove(dev(1));
    assert_eq!(l.version, 2);
    assert_eq!(l.devices, []);
}

#[test]
fn snap_nudges_to_nearest_edge_within_radius() {
    let mut l = Layout::default();
    l.place_new(dev(1), vec![fhd()]);
    l.place_new(dev(2), vec![fhd()]);
    // Dragged to 1930: 10 px gap to dev(1)'s right edge.
    assert_eq!(
        l.snap(dev(2), Point::new(1930.0, 40.0), 16.0),
        Point::new(1920.0, 40.0)
    );
    // Overlapping by 5 px also snaps back to touching.
    assert_eq!(
        l.snap(dev(2), Point::new(1915.0, 40.0), 16.0),
        Point::new(1920.0, 40.0)
    );
    // Too far away.
    assert_eq!(
        l.snap(dev(2), Point::new(1960.0, 40.0), 16.0),
        Point::new(1960.0, 40.0)
    );
    // Below dev(1), 8 px gap: snaps vertically.
    assert_eq!(
        l.snap(dev(2), Point::new(200.0, 1088.0), 16.0),
        Point::new(200.0, 1080.0)
    );
    // Diagonal, no shared edge segment: nothing to snap to.
    assert_eq!(
        l.snap(dev(2), Point::new(1925.0, 1085.0), 16.0),
        Point::new(1925.0, 1085.0)
    );
}

#[test]
fn crossing_lands_on_neighbour() {
    let l = layout(vec![
        at(dev(1), 0.0, 0.0, vec![fhd()]),
        at(dev(2), 1920.0, 100.0, vec![fhd()]),
        at(dev(3), 1922.0 + 1920.0, 100.0, vec![fhd()]),
    ]);
    // Just outside dev(1)'s right edge, within the barrier.
    assert_eq!(
        l.crossing(dev(1), Point::new(1920.0, 500.0)),
        Some((dev(2), Point::new(1921.0, 500.0)))
    );
    // Last pixel inside also counts.
    assert_eq!(
        l.crossing(dev(1), Point::new(1919.0, 500.0)),
        Some((dev(2), Point::new(1921.0, 500.0)))
    );
    // Above the barrier segment (dev(2) starts at y = 100): no crossing.
    assert_eq!(l.crossing(dev(1), Point::new(1920.0, 50.0)), None);
    // Far inside: no crossing.
    assert_eq!(l.crossing(dev(1), Point::new(1000.0, 500.0)), None);
    // dev(2) -> dev(3) across a 2 px gap; local coords of dev(2).
    assert_eq!(
        l.crossing(dev(2), Point::new(1920.0, 10.0)),
        Some((dev(3), Point::new(3842.0, 110.0)))
    );
    // Leftwards back to dev(1).
    assert_eq!(
        l.crossing(dev(2), Point::new(-0.5, 10.0)),
        Some((dev(1), Point::new(1918.5, 110.0)))
    );
}
