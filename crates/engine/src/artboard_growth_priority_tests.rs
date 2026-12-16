use super::*;

fn setup(width: u32, board: bool) -> (Session, Option<LayerId>) {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": width, "height": 80, "background": "transparent"})).unwrap();
    let board = board.then(|| LayerId(session.execute("layer.new.artboard", json!({"rect": [0, 0, 100, 80]})).unwrap()["layer"].as_u64().unwrap()));
    (session, board)
}

fn square(s: &mut Session, rect: Rect) -> LayerId {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    surface.fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
    s.edit("Seed loose layer", |doc, active| {
        let layer = Layer::new("Loose", LayerContent::Raster(surface));
        let id = layer.id;
        doc.layers.push(layer);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    crate::layer_multi_cmds::layer_bounds(s.active().unwrap().doc.layer(id).unwrap()).unwrap()
}

#[test]
fn loose_layer_growth_carries_selection_and_samplers_and_is_one_undo() {
    let (mut s, board) = setup(100, true);
    let id = square(&mut s, Rect::new(10, 10, 30, 30));
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.active_mut().unwrap().color_samplers.push([5.0, 5.0]);
    let steps = s.active().unwrap().history.past_len();
    s.execute("layer.translate", json!({"layer": id.0, "dx": -60, "dy": 0, "selection": true})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.size.width, 200, "grow left by a whole canvas width");
    assert!(st.doc.bounds().contains_rect(&bounds(&s, id)));
    assert_eq!(st.doc.selection.as_ref().unwrap().content_bounds(), bounds(&s, id));
    assert_eq!(st.color_samplers, [[105.0, 5.0]], "the canvas-origin shift follows the pixels");
    assert_eq!(st.doc.layer(board.unwrap()).unwrap().artboard().unwrap().rect.x0, 100);
    assert_eq!(st.history.past_len(), steps + 1);
    s.undo();
    assert_eq!(s.active().unwrap().doc.size.width, 100);
    assert_eq!(bounds(&s, id), Rect::new(10, 10, 30, 30));
}

#[test]
fn ordinary_documents_and_mask_only_moves_keep_the_canvas() {
    let (mut s, _) = setup(100, false);
    let id = square(&mut s, Rect::new(10, 10, 30, 30));
    s.execute("layer.translate", json!({"layer": id.0, "dx": -60, "dy": 0})).unwrap();
    assert_eq!(s.active().unwrap().doc.size.width, 100);
    let (mut s, _) = setup(100, true);
    let id = square(&mut s, Rect::new(90, 10, 110, 30));
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.layerMask.linked", json!({"linked": false})).unwrap();
    s.execute("layer.translate", json!({"layer": id.0, "dx": 1, "dy": 0, "target": "mask"})).unwrap();
    assert_eq!(s.active().unwrap().doc.size.width, 100);
    s.execute("layer.translate", json!({"layer": id.0, "dx": 1, "dy": 0})).unwrap();
    assert_eq!(s.active().unwrap().doc.size.width, 200);
}

#[test]
fn a_layer_inside_a_board_never_grows_the_canvas() {
    let (mut s, board) = setup(100, true);
    let id = square(&mut s, Rect::new(10, 10, 30, 30));
    s.edit("Nest fixture", |doc, _| {
        let index = doc.layers.iter().position(|layer| layer.id == id).unwrap();
        let layer = doc.layers.remove(index);
        let LayerContent::Group(group) = &mut doc.layer_mut(board.unwrap()).unwrap().content else { panic!("board") };
        group.children.push(layer);
        Ok(())
    })
    .unwrap();
    s.execute("layer.translate", json!({"layer": id.0, "dx": 300, "dy": 0})).unwrap();
    assert_eq!(s.active().unwrap().doc.size.width, 100);
}

#[test]
fn near_the_size_limit_canvas_growth_falls_back_to_the_exact_span() {
    let (mut s, _) = setup(200_000, true);
    let id = square(&mut s, Rect::new(199_970, 2, 199_990, 8));
    s.execute("layer.translate", json!({"layer": id.0, "dx": 20, "dy": 0})).unwrap();
    assert_eq!(s.active().unwrap().doc.size.width, 200_010);
    assert!(s.active().unwrap().doc.bounds().contains_rect(&bounds(&s, id)));
}
