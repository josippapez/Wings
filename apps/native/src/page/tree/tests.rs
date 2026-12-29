use super::*;
use serde_json::json;

fn tree(children: Value) -> Result<Tree, TreeError> {
    Tree::parse(&json!({"id":0,"type":"#root","props":{},"children":children}).to_string())
}

fn button(props: Value) -> Value {
    json!({"id":2,"type":"Button","props":props,"children":[{"id":3,"type":"#text","text":"Go"}]})
}

#[test]
fn a_page_paints_in_the_colours_of_its_palette_and_the_apps_for_the_rest() {
    let painted = |palette: Value| {
        Tree::parse(&json!({"id":0,"type":"#root","props":{"palette":palette},"children":[]}).to_string())
            .unwrap()
            .palette
    };
    let palette = painted(json!({
        "page": "#1f1a15", "text": "#F0E7D7", "popover": "#3a3229",
        // Not colours: the app's stay.
        "muted": "red", "info": "#12345", "danger": 7,
        "ground": {"from": "#1f1a15", "to": "#312a22", "angle": -90},
    }))
    .unwrap();
    assert_eq!((palette.surface, palette.foreground), (0x1f1a15, 0xf0e7d7));
    assert_eq!(palette.popover, 0x3a3229f2, "see-through as the app's popover");
    let app = crate::theme::Palette::app();
    assert_eq!((palette.muted_foreground, palette.info, palette.danger), (app.muted_foreground, app.info, app.danger));
    assert_eq!(palette.ground, Some((0x1f1a15, 0x312a22, 270.0)));
    // Nothing it can paint is no palette at all.
    assert_eq!(painted(json!({"page": "url(x)"})), None);
    assert_eq!(tree(json!([])).unwrap().palette, None);
}

/// A page of one `Page` with a toolbar fills the frame without asking, so its toolbar is not inside the shell's padding.
#[test]
fn a_page_with_a_toolbar_fills_the_frame_without_asking() {
    let toolbar = json!({"id":4,"type":"Slot","props":{"name":"toolbar"},"children":[
        {"id":5,"type":"Toolbar","props":{},"children":[]}]});
    let page = |slots: Vec<Value>| json!({"id":1,"type":"Page","props":{},"children":slots});
    assert!(tree(json!([page(vec![toolbar])])).unwrap().fill);
    assert!(!tree(json!([page(vec![])])).unwrap().fill, "no toolbar: the shell pads it");
    assert!(!tree(json!([button(json!({}))])).unwrap().fill, "not a page");
}

/// A badge with no variant is the quiet secondary pill, not the loud filled default one; asking for it still works.
#[test]
fn a_badge_with_no_variant_is_the_quiet_pill() {
    let variants: Vec<_> = tree(json!([
        {"id":1,"type":"Badge","props":{},"children":[]},
        {"id":2,"type":"Badge","props":{"variant":"default"},"children":[]},
        {"id":3,"type":"Badge","props":{"variant":"outline"},"children":[]},
    ]))
    .unwrap()
    .children
    .iter()
    .map(|node| match node {
        Node::Badge(badge) => badge.variant,
        _ => panic!("a badge"),
    })
    .collect();
    assert_eq!(variants, [Variant::Secondary, Variant::Default, Variant::Outline]);
}

#[test]
fn parses_a_page_into_its_parts() {
    let parsed = tree(json!([{"id":1,"type":"Page","props":{"flush":true},"children":[
        {"id":4,"type":"Slot","props":{"name":"toolbar"},"children":[
            {"id":5,"type":"Toolbar","props":{},"children":[
                {"id":6,"type":"Slot","props":{"name":"title"},"children":[{"id":7,"type":"#text","text":"Pilot"}]}]}]},
        {"id":8,"type":"Slot","props":{"name":"body"},"children":[
            button(json!({"variant":"outline","onClick":"2:onClick"}))]}]}]))
    .unwrap();
    let Node::Page(page) = &parsed.children[0] else {
        panic!("a page")
    };
    assert!(page.flush);
    let Node::Toolbar(toolbar) = &page.toolbar[0] else {
        panic!("a toolbar")
    };
    assert_eq!(plain_text(&toolbar.title), "Pilot");
    let Node::Button(button) = &page.body[0] else {
        panic!("a button")
    };
    assert_eq!(button.variant, Variant::Outline);
    assert_eq!(button.on_click.as_deref(), Some("2:onClick"));
    assert_eq!(parsed.text(), "Pilot Go");
}

#[test]
fn a_button_and_a_text_keep_their_title_and_none_when_it_is_absent_or_empty() {
    let parsed = tree(json!([
        button(json!({"title":"Opens a terminal"})),
        button(json!({"title":""})),
        button(json!({})),
        {"id":50,"type":"Text","props":{"title":"/work"},"children":[]},
        {"id":51,"type":"Text","props":{},"children":[]},
    ]))
    .unwrap();
    let titles: Vec<_> = parsed
        .children
        .iter()
        .map(|node| match node {
            Node::Button(button) => button.title.as_deref(),
            Node::Text(text) => text.title.as_deref(),
            _ => panic!("a button or a text"),
        })
        .collect();
    assert_eq!(
        titles,
        [Some("Opens a terminal"), None, None, Some("/work"), None]
    );
}

#[test]
fn a_list_button_keeps_its_title() {
    let parsed = tree(json!([
        {"id":1,"type":"ListButton","props":{"title":"Open Changes"},"children":[]},
        {"id":2,"type":"ListButton","props":{},"children":[]},
    ]))
    .unwrap();
    let titles: Vec<_> = parsed
        .children
        .iter()
        .map(|node| match node {
            Node::ListButton(item) => item.button.title.as_deref(),
            _ => panic!("a list button"),
        })
        .collect();
    assert_eq!(titles, [Some("Open Changes"), None]);
}

#[test]
fn a_button_keeps_its_size_and_a_chip_its_pressed_state() {
    let parsed = tree(json!([
        button(json!({"size":"sm"})),
        button(json!({"chip":true,"pressed":true})),
        button(json!({"size":"huge"})),
    ]))
    .unwrap();
    let buttons: Vec<_> = parsed
        .children
        .iter()
        .map(|node| match node {
            Node::Button(button) => (button.size, button.chip, button.pressed),
            _ => panic!("a button"),
        })
        .collect();
    assert_eq!(
        buttons,
        [
            (ButtonSize::Sm, false, false),
            (ButtonSize::Default, true, true),
            (ButtonSize::Default, false, false),
        ]
    );
}

#[test]
fn a_button_is_round_only_when_it_says_so() {
    let parsed = tree(json!([
        button(json!({"size":"icon-sm","round":true})),
        button(json!({"round":"yes"})),
        button(json!({})),
    ]))
    .unwrap();
    let round: Vec<_> = parsed
        .children
        .iter()
        .map(|node| matches!(node, Node::Button(button) if button.round))
        .collect();
    assert_eq!(round, [true, false, false]);
}

#[test]
fn unknown_components_are_dropped_with_what_is_in_them() {
    let parsed = tree(json!([
        {"id":1,"type":"Hologram","props":{},"children":[{"id":2,"type":"#text","text":"never"}]},
        {"id":3,"type":"Stack","props":{},"children":[
            {"id":4,"type":"script","props":{},"children":[]},
            {"id":5,"type":"#text","text":"kept"}]},
    ]))
    .unwrap();
    assert_eq!(parsed.children.len(), 1);
    assert_eq!(parsed.text(), "kept");
}

/// A page's `toasts` slot holds `Toast`s, which keep their tone, text and dismiss handler.
#[test]
fn a_page_takes_toasts_in_a_slot_of_their_own() {
    let parsed = tree(json!([{"id":1,"type":"Page","props":{},"children":[
        slot("body", json!([text(2, "Body")])),
        slot("toasts", json!([
            {"id":3,"type":"Toast","props":{"tone":"danger","onDismiss":"3:onDismiss"},"children":[text(4, "Could not add it")]}]))]}]))
    .unwrap();
    let Node::Page(page) = &parsed.children[0] else { panic!("a page") };
    assert_eq!(plain_text(&page.body), "Body");
    let [Node::Toast(toast)] = &page.toasts[..] else { panic!("a toast") };
    assert_eq!((toast.tone, plain_text(&toast.children), toast.on_dismiss.as_deref()), (Some(Tone::Danger), "Could not add it".to_owned(), Some("3:onDismiss")));
}

#[test]
fn unknown_values_are_the_defaults_and_a_bad_handler_is_none() {
    let parsed = tree(json!([
        button(json!({"variant":"flashy","onClick":"../../etc"})),
        button(json!({"onClick":"2:onClick","disabled":true})),
        {"id":9,"type":"Stack","props":{"gap":"huge"},"children":[]},
    ]))
    .unwrap();
    let Node::Button(first) = &parsed.children[0] else {
        panic!("a button")
    };
    assert_eq!(
        (first.variant, first.on_click.clone()),
        (Variant::Default, None)
    );
    let Node::Button(disabled) = &parsed.children[1] else {
        panic!("a button")
    };
    assert!(disabled.disabled && disabled.on_click.is_none());
    let Node::Stack(stack) = &parsed.children[2] else {
        panic!("a stack")
    };
    assert_eq!(stack.gap, Gap::M);
}

#[test]
fn notices_spinners_checkboxes_and_confirms_have_only_their_supported_parts() {
    let parsed = tree(json!([
        {"id":1,"type":"Notice","props":{"tone":"warn"},"children":[text(2, "Careful")]},
        {"id":3,"type":"Spinner","props":{"size":"large","label":"Refreshing"},"children":[]},
        {"id":4,"type":"Checkbox","props":{"checked":true,"onChange":"4:onChange"},"children":[text(5, "Delete branch")]},
        {"id":6,"type":"Confirm","props":{},"children":[
            slot("title", json!([text(7, "Remove?")])),
            slot("body", json!([text(8, "This cannot be undone.")])),
            slot("actions", json!([button(json!({"onClick":"9:onClick"}))]))]}]))
    .unwrap();
    let Node::Notice(notice) = &parsed.children[0] else {
        panic!("a notice")
    };
    assert_eq!(
        (notice.tone, plain_text(&notice.children)),
        (Some(Tone::Warn), "Careful".to_owned())
    );
    let Node::Spinner(spinner) = &parsed.children[1] else {
        panic!("a spinner")
    };
    assert!(spinner.large && spinner.label == "Refreshing");
    let Node::Checkbox(checkbox) = &parsed.children[2] else {
        panic!("a checkbox")
    };
    assert_eq!(
        (
            checkbox.checked,
            checkbox.on_change.as_deref(),
            plain_text(&checkbox.children)
        ),
        (true, Some("4:onChange"), "Delete branch".to_owned())
    );
    let Node::Confirm(confirm) = &parsed.children[3] else {
        panic!("a confirm")
    };
    assert_eq!(plain_text(&confirm.title), "Remove?");
    assert_eq!(plain_text(&confirm.body), "This cannot be undone.");
    assert_eq!(plain_text(&confirm.actions), "Go");
}

#[test]
fn a_checkbox_can_be_a_switch_named_by_its_label() {
    let parsed = tree(json!([
        {"id":1,"type":"Checkbox","props":{"checked":true,"switch":true,"label":"Keep issues local","onChange":"1:onChange"},"children":[]},
        {"id":2,"type":"Checkbox","props":{"checked":true},"children":[text(3, "Plain")]}]))
    .unwrap();
    let (Node::Checkbox(switch), Node::Checkbox(plain)) = (&parsed.children[0], &parsed.children[1]) else {
        panic!("two checkboxes")
    };
    assert_eq!((switch.switch, switch.label.as_str()), (true, "Keep issues local"));
    assert!(!plain.switch);
}

fn slot(name: &str, children: Value) -> Value {
    json!({"id":90,"type":"Slot","props":{"name":name},"children":children})
}

fn text(id: u64, text: &str) -> Value {
    json!({"id":id,"type":"#text","text":text})
}

fn parse_one(node: Value) -> Node {
    tree(json!([node])).unwrap().children.remove(0)
}

#[test]
fn a_chat_column_rises_in_a_scroll_that_follows_its_end_and_its_thinking_shimmers() {
    let Node::Scroll(scroll) = parse_one(json!({"id":1,"type":"Scroll","props":{"follow":"end"},"children":[
        {"id":2,"type":"Stack","props":{"enter":"rise"},"children":[
            {"id":3,"type":"Text","props":{"shimmer":true},"children":[text(4, "Thinking")]}
        ]}
    ]})) else { panic!() };
    assert!(scroll.follow_end && scroll.on_reach_start.is_none());
    let Node::Scroll(older) = parse_one(json!({"id":1,"type":"Scroll","props":{"follow":"end","onReachStart":"1:onReachStart"},"children":[]})) else { panic!() };
    assert_eq!(older.on_reach_start.as_deref(), Some("1:onReachStart"));
    let Node::Stack(column) = &scroll.children[0] else { panic!() };
    assert!(column.enter);
    let Node::Text(thinking) = &column.children[0] else { panic!() };
    assert!(thinking.shimmer);
    assert_eq!(thinking.since, None);
    let Node::Text(running) = parse_one(json!({"id":1,"type":"Text","props":{"shimmer":true,"since":1_763_470_000_000u64},"children":[text(2, "Running pnpm test")]})) else { panic!() };
    assert_eq!(running.since, Some(1_763_470_000_000));
    assert_eq!(thinking.children[0].id(), Some(4));
    let Node::Scroll(plain) = parse_one(json!({"id":1,"type":"Scroll","props":{},"children":[
        {"id":2,"type":"Stack","props":{"enter":"fade"},"children":[]}
    ]})) else { panic!() };
    assert!(!plain.follow_end);
    assert!(matches!(&plain.children[0], Node::Stack(stack) if !stack.enter));
}

#[test]
fn a_scroll_takes_a_place_to_scroll_to_and_children_to_track() {
    let scroll = |props: Value| match parse_one(json!({"id":1,"type":"Scroll","props":props,"children":[]})) {
        Node::Scroll(scroll) => scroll,
        _ => panic!(),
    };
    let plain = scroll(json!({}));
    assert_eq!((plain.scroll_to, plain.track.is_empty(), plain.on_track), (None, true, None));
    let aimed = scroll(json!({"scrollTo":{"index":7,"token":3},"track":[2,5,9,"x",-1],"onTrack":"1:onTrack"}));
    assert_eq!(aimed.scroll_to, Some((7, 3)));
    assert_eq!(aimed.track, [2, 5, 9]);
    assert_eq!(aimed.on_track.as_deref(), Some("1:onTrack"));
    assert_eq!((plain.on_follow, scroll(json!({"onFollow":"1:onFollow"})).on_follow.as_deref()), (None, Some("1:onFollow")));
    // A place that isn't two whole numbers is no place.
    assert_eq!(scroll(json!({"scrollTo":{"index":-1,"token":3}})).scroll_to, None);
    assert_eq!(scroll(json!({"scrollTo":{"index":1}})).scroll_to, None);
    // A slim pane, like a rail, is as narrow as asked down to 16 points.
    let Node::Split(rail) = parse_one(json!({"id":1,"type":"Split","props":{"defaultSize":26},"children":[]})) else { panic!() };
    assert_eq!(rail.size, 26.0);
}

#[test]
fn a_scroll_takes_a_text_scale_within_reason() {
    let scale = |props: Value| match parse_one(json!({"id":1,"type":"Scroll","props":props,"children":[]})) {
        Node::Scroll(scroll) => scroll.text_scale,
        _ => panic!(),
    };
    assert_eq!(scale(json!({})), None);
    assert_eq!(scale(json!({"textScale":1.25})), Some(1.25));
    assert_eq!(scale(json!({"textScale":40})), Some(2.0));
    assert_eq!(scale(json!({"textScale":0})), Some(0.5));
    assert_eq!(scale(json!({"textScale":"big"})), None);
}

/// A Markdown quote's bar is a prop of the stack, so it is drawn by the box and never copied as a word.
#[test]
fn a_stack_with_quote_set_is_a_quote_and_a_plain_one_is_not() {
    let quote = |props: serde_json::Value| match parse_one(json!({"id":1,"type":"Stack","props":props,"children":[]})) {
        Node::Stack(stack) => stack.quote,
        _ => panic!("a stack"),
    };
    assert!(quote(json!({"quote":true})));
    assert!(!quote(json!({})));
    assert!(!quote(json!({"quote":"yes"})));
}

/// A Live card's icon sits in a tile the box draws; a prop it doesn't know leaves the stack plain.
#[test]
fn a_stack_with_a_tile_is_one_and_an_unknown_tile_is_not() {
    let tile = |props: serde_json::Value| match parse_one(json!({"id":1,"type":"Stack","props":props,"children":[]})) {
        Node::Stack(stack) => stack.tile,
        _ => panic!("a stack"),
    };
    assert_eq!(tile(json!({"tile":"icon"})), Some(Tile::Icon));
    assert_eq!(tile(json!({"tile":"success"})), Some(Tile::Success));
    assert_eq!(tile(json!({"tile":"danger"})), Some(Tile::Danger));
    assert_eq!(tile(json!({"tile":"big"})), None);
    assert_eq!(tile(json!({})), None);
}

/// A plugin's settings page grouped its rows in a plain card, with no hairlines between them as Wings' own have.
#[test]
fn a_card_of_rows_says_so_and_a_plain_or_raised_one_does_not() {
    let card = |variant: serde_json::Value| match parse_one(json!({"id":1,"type":"Card","props":{"variant":variant},"children":[]})) {
        Node::Card(card) => (card.rows, card.raised),
        _ => panic!("a card"),
    };
    assert_eq!(card(json!("rows")), (true, false));
    let Node::Card(scrolls) = parse_one(json!({"id":1,"type":"Card","props":{"scroll":true},"children":[]})) else { panic!("a card") };
    assert!(scrolls.scrolls);
    assert_eq!(card(json!("raised")), (false, true));
    let Node::Card(pill) = parse_one(json!({"id":1,"type":"Card","props":{"variant":"pill"},"children":[]})) else { panic!("a card") };
    assert!(pill.pill && !pill.raised && !pill.rows);
    assert_eq!(card(serde_json::Value::Null), (false, false));
}

/// A time tracker's running timers showed as a green dot beside each; their card is tinted green instead.
#[test]
fn a_card_takes_a_tone() {
    let tone = |props: serde_json::Value| match parse_one(json!({"id":1,"type":"Card","props":props,"children":[]})) {
        Node::Card(card) => card.tone,
        _ => panic!("a card"),
    };
    assert_eq!(tone(json!({"variant":"rows","tone":"success"})), Some(Tone::Success));
    assert_eq!(tone(json!({"variant":"rows"})), None);
}

#[test]
fn card_heading_list_and_list_item_hold_their_children() {
    let Node::Card(card) = parse_one(json!({"id":1,"type":"Card","props":{},"children":[
        {"id":2,"type":"Heading","props":{},"children":[text(3, "Usage")]},
        {"id":4,"type":"List","props":{},"children":[
            {"id":5,"type":"ListItem","props":{},"children":[text(6, "one")]},
            // A slot out of place has nothing to belong to.
            slot("note", json!([text(7, "lost")]))]}]}))
    else {
        panic!("a card")
    };
    assert_eq!(plain_text(&card.children), "Usageone");
    let [Node::Heading(_), Node::List(list)] = card.children.as_slice() else {
        panic!("a heading and a list")
    };
    assert!(matches!(list.children.as_slice(), [Node::ListItem(_)]));
}

#[test]
fn a_list_items_actions_slot_is_its_actions_and_not_one_of_its_parts() {
    let Node::ListItem(item) = parse_one(
        json!({"id":1,"type":"ListItem","props":{},"children":[
        text(2, "Code review"),
        slot("actions", json!([{"id":4,"type":"Button","props":{"onClick":"4:click"},"children":[text(5, "Edit")]}]))]}),
    ) else {
        panic!("a list item")
    };
    assert_eq!(plain_text(&item.children), "Code review");
    assert!(matches!(item.actions.as_slice(), [Node::Button(_)]));
}

#[test]
fn a_heading_of_level_3_names_a_section() {
    let section = |props: Value| match parse_one(
        json!({"id":1,"type":"Heading","props":props,"children":[text(2, "Entries")]}),
    ) {
        Node::Heading(heading) => heading.section,
        other => panic!("a heading, not {other:?}"),
    };
    // It was drawn as every other heading, small and muted, where the desktop draws a section's 14px title.
    assert!(section(json!({"level":3})));
    assert!(!section(json!({"level":2})));
    assert!(!section(json!({})));
}

#[test]
fn only_a_text_input_of_type_password_is_a_password() {
    let password = |kind: &str, kind_prop: &str| match parse_one(
        json!({"id":1,"type":kind,"props":{"label":"Token","type":kind_prop},"children":[]}),
    ) {
        Node::Input(input) => input.password,
        other => panic!("{other:?}"),
    };
    assert!(password("TextInput", "password"));
    assert!(!password("TextInput", "time"));
    assert!(!password("TextInput", "text"));
    assert!(!password("Textarea", "password"));
}

#[test]
fn a_textarea_takes_shift_tab_and_history_keys_only_when_the_page_asks() {
    let props = |props: Value| match parse_one(json!({"id":1,"type":"Textarea","props":props,"children":[]})) {
        Node::Input(input) => (input.takes_shift_tab, input.history_keys),
        other => panic!("{other:?}"),
    };
    assert_eq!(props(json!({"takesShiftTab":true,"historyKeys":true})), (true, true));
    assert_eq!(props(json!({"takesShiftTab":true})), (true, false));
    assert_eq!(props(json!({"historyKeys":false})), (false, false));
    assert_eq!(props(json!({})), (false, false));
}

/// A row can center what it holds, as a picture in its dialog asks: "center" was read as the start, so the picture sat
/// at the dialog's left.
#[test]
fn a_row_centers_what_it_holds_when_asked() {
    let justify = |props: Value| match parse_one(json!({"id":1,"type":"Row","props":props,"children":[]})) {
        Node::Row(row) => row.justify,
        other => panic!("{other:?}"),
    };
    assert_eq!(justify(json!({"justify":"center"})), Justify::Center);
    assert_eq!(justify(json!({})), Justify::Start);
}

#[test]
fn a_field_highlights_its_first_option_unless_the_page_sends_auto_highlight_false() {
    let auto = |props: Value| match parse_one(json!({"id":1,"type":"Textarea","props":props,"children":[]})) {
        Node::Input(input) => input.auto_highlight,
        other => panic!("{other:?}"),
    };
    assert!(auto(json!({})));
    assert!(auto(json!({"autoHighlight":true})));
    assert!(auto(json!({"autoHighlight":"no"})));
    assert!(!auto(json!({"autoHighlight":false})));
}

#[test]
fn a_stack_marks_the_words_it_is_given_and_one_inside_it_marks_them_as_the_hit_in_use() {
    let find = |props: Value| match parse_one(json!({"id":1,"type":"Stack","props":props,"children":[]})) {
        Node::Stack(stack) => (stack.find, stack.find_current),
        other => panic!("{other:?}"),
    };
    assert_eq!(find(json!({"find":"  Build IT "})), (Some("build it".into()), false));
    assert_eq!(find(json!({"find":"   "})), (None, false));
    assert_eq!(find(json!({"find":7,"findCurrent":true})), (None, true));
    assert_eq!(find(json!({"find":"x".repeat(5_000)})).0.map(|words| words.len()), Some(200));
}

#[test]
fn a_textarea_takes_tab_only_when_the_page_asks() {
    let takes = |props: Value| match parse_one(json!({"id":1,"type":"Textarea","props":props,"children":[]})) {
        Node::Input(input) => input.takes_tab,
        other => panic!("{other:?}"),
    };
    assert!(takes(json!({"takesTab":true})));
    assert!(!takes(json!({"takesTab":false})));
    assert!(!takes(json!({})));
}

#[test]
fn a_dot_has_a_tone_or_is_green() {
    let dot = |props| match parse_one(json!({"id":1,"type":"Dot","props":props,"children":[]}))
    {
        Node::Dot(dot) => dot.tone,
        _ => panic!("a dot"),
    };
    assert_eq!(dot(json!({})), None);
    assert_eq!(dot(json!({"tone":"danger"})), Some(Tone::Danger));
    assert_eq!(dot(json!({"tone":"muted"})), Some(Tone::Muted));
    assert_eq!(dot(json!({"tone":"purple"})), None);
    assert_eq!(dot(json!({"tone":7})), None);
}

#[test]
fn a_dot_can_show_an_agents_state() {
    let state = |props| match parse_one(json!({"id":1,"type":"Dot","props":props,"children":[]})) {
        Node::Dot(dot) => dot.state,
        _ => panic!("a dot"),
    };
    assert_eq!(state(json!({"state":"working"})), Some(crate::agents::AgentState::Working));
    assert_eq!(state(json!({"state":"blocked"})), Some(crate::agents::AgentState::Blocked));
    assert_eq!(state(json!({"state":"asleep"})), None);
}

fn gauge(props: Value, children: Value) -> Gauge {
    match parse_one(json!({"id":1,"type":"Gauge","props":props,"children":children})) {
        Node::Gauge(gauge) => gauge,
        _ => panic!("a gauge"),
    }
}

#[test]
fn a_gauge_has_a_label_a_bounded_percent_levels_and_a_note() {
    let full = gauge(
        json!({"label":"Memory","percent":42.5,"levels":[70,90]}),
        json!([slot("note", json!([text(2, "Resets in 2h")]))]),
    );
    assert_eq!(full.label, "Memory");
    assert_eq!(full.percent, 42.5);
    assert_eq!(full.levels, Some((70.0, 90.0)));
    assert_eq!(plain_text(&full.note), "Resets in 2h");
    let marked = gauge(json!({"label":"Memory"}), json!([slot("badge", json!([text(2, "2x")]))]));
    assert_eq!((plain_text(&marked.badge).as_str(), marked.note.len()), ("2x", 0));
    let parts = |parts: Value| gauge(json!({"label":"x","parts":parts}), json!([])).parts;
    assert_eq!([parts(json!(2)), parts(Value::Null), parts(json!(0)), parts(json!(1e300))], [2, 1, 1, 10]);

    // A page that sends nonsense gets a bar that is empty or full, not one that draws outside its box.
    let bounded =
        |percent: Value| gauge(json!({"label":"x","percent":percent}), json!([])).percent;
    assert_eq!(bounded(json!(-5)), 0.0);
    assert_eq!(bounded(json!(1e300)), 100.0);
    assert_eq!(bounded(json!("40")), 0.0);
    assert_eq!(bounded(Value::Null), 0.0);

    let none = gauge(json!({}), json!([]));
    assert_eq!(
        (none.label.as_str(), none.percent, none.levels),
        ("", 0.0, None)
    );
    assert!(none.note.is_empty());
    // Levels are two numbers or nothing.
    for levels in [
        json!([70]),
        json!([1, 2, 3]),
        json!(["a", "b"]),
        json!(70),
        json!([70, null]),
    ] {
        assert_eq!(
            gauge(json!({"levels":levels}), json!([])).levels,
            None,
            "{levels}"
        );
    }
}

#[test]
fn a_gauge_turns_warn_and_danger_at_its_levels() {
    let level = |percent: f64, levels: Value| {
        gauge(json!({"percent":percent,"levels":levels}), json!([])).level()
    };
    assert_eq!(level(40.0, json!([70, 90])), Level::Normal);
    assert_eq!(level(69.0, json!([70, 90])), Level::Normal);
    assert_eq!(level(70.0, json!([70, 90])), Level::Warn);
    assert_eq!(level(85.0, json!([70, 90])), Level::Warn);
    assert_eq!(level(90.0, json!([70, 90])), Level::Danger);
    assert_eq!(level(100.0, json!([70, 90])), Level::Danger);
    assert_eq!(level(99.0, json!(null)), Level::Normal);
}

#[test]
fn a_disclosure_has_a_summary_and_a_body() {
    let Node::Disclosure(disclosure) =
        parse_one(json!({"id":1,"type":"Disclosure","props":{},"children":[
        slot("body", json!([text(2, "details")])),
        slot("summary", json!([text(3, "2 need sign-in")]))]}))
    else {
        panic!("a disclosure")
    };
    assert_eq!(plain_text(&disclosure.summary), "2 need sign-in");
    assert_eq!(plain_text(&disclosure.body), "details");
    assert_eq!(disclosure.id, 1);
}

fn select(props: Value) -> Select {
    match parse_one(json!({"id":1,"type":"Select","props":props,"children":[]})) {
        Node::Select(select) => select,
        _ => panic!("a select"),
    }
}

#[test]
fn chips_can_be_a_segmented_toggle_and_a_select_cannot() {
    let props = json!({"label":"Mode","segmented":true,"options":[{"value":"a"}]});
    let Node::Chips(chips) = parse_one(json!({"id":1,"type":"Chips","props":props,"children":[]})) else {
        panic!("chips")
    };
    assert!(chips.segmented);
    assert!(!select(props).segmented);
}

#[test]
fn a_select_has_options_a_value_and_a_handler() {
    let select = select(
        json!({"label":"Session","value":"b","onChange":"1:onChange","options":[
        {"value":"a","label":"Alpha"},
        {"value":"b","label":"Beta","disabled":true},
        {"value":"c"},
        {"label":"no value"},
        "not an object",
        {"value":3,"label":"not a string"}]}),
    );
    assert_eq!(select.label, "Session");
    assert_eq!(select.on_change.as_deref(), Some("1:onChange"));
    assert_eq!(
        select.options,
        [
            SelectOption {
                value: "a".into(),
                label: "Alpha".into(),
                disabled: false,
                detail: None,
                toggle: None,
                heading: false,
                checked: None,
                trailing: None,
                pill: None,
                children: Vec::new(),
            },
            SelectOption {
                value: "b".into(),
                label: "Beta".into(),
                disabled: true,
                detail: None,
                toggle: None,
                heading: false,
                checked: None,
                trailing: None,
                pill: None,
                children: Vec::new(),
            },
            // No label is the value, so the option still shows something.
            SelectOption {
                value: "c".into(),
                label: "c".into(),
                disabled: false,
                detail: None,
                toggle: None,
                heading: false,
                checked: None,
                trailing: None,
                pill: None,
                children: Vec::new(),
            },
        ]
    );
    assert_eq!((select.current(), select.shown()), (Some("b"), "Beta"));
}

#[test]
fn a_select_option_can_be_a_toggle_with_a_detail_and_a_select_can_carry_a_badge() {
    let chosen = select(json!({"label":"Model","badge":"Ultracode","options":[
        {"value":"a"},
        {"value":"u","label":"Ultracode","detail":"Plans bigger work","toggle":true},
        {"value":"v","toggle":"on"}]}));
    assert_eq!(chosen.badge.as_deref(), Some("Ultracode"));
    assert_eq!(chosen.options[0].toggle, None);
    assert_eq!((chosen.options[1].toggle, chosen.options[1].detail.as_deref()), (Some(true), Some("Plans bigger work")));
    assert_eq!(chosen.options[2].toggle, None);
    assert_eq!(select(json!({"badge":""})).badge, None);
}

#[test]
fn a_select_menu_can_have_headings_rows_that_say_whether_they_are_checked_and_its_own_trigger_text() {
    let grouped = select(json!({"label":"Model","display":"Opus 5.5 · High","value":"model:opus","options":[
        {"value":"h:model","label":"Model","heading":true},
        {"value":"model:opus","label":"Opus 5.5","detail":"Most capable","checked":true},
        {"value":"effort:low","label":"Low","checked":false},
        {"value":"x"}]}));
    assert_eq!(grouped.shown(), "Opus 5.5 · High");
    let [heading, opus, low, plain] = &grouped.options[..] else { panic!("four options") };
    assert_eq!((heading.heading, opus.heading), (true, false));
    assert_eq!((opus.checked, opus.detail.as_deref(), low.checked, plain.checked), (Some(true), Some("Most capable"), Some(false), None));
    // A row can open levels of its own, one level deep, and say where it is and with what pill.
    let effort = select(json!({"options":[
        {"value":"e","label":"Effort","trailing":"High","pill":"Recommended","options":[
            {"value":"effort:low","label":"Low","checked":false,"options":[{"value":"deeper"}]},
            {"value":"effort:high","label":"High","checked":true}]}]}));
    let row = &effort.options[0];
    assert_eq!((row.trailing.as_deref(), row.pill.as_deref(), row.children.len()), (Some("High"), Some("Recommended"), 2));
    assert_eq!((row.children[1].checked, row.children[0].children.len()), (Some(true), 0));
    // An empty display is none: the select shows its option.
    assert_eq!(select(json!({"display":"","value":"a","options":[{"value":"a","label":"Alpha"}]})).shown(), "Alpha");
}

/// Tabs of the "line" variant are chips the app underlines; a select has no such look.
#[test]
fn chips_can_be_line_tabs_and_a_select_cannot() {
    let props = json!({"label":"Pull request","line":true,"options":[{"value":"a"}]});
    let Node::Chips(tabs) =
        parse_one(json!({"id":1,"type":"Chips","props":props,"children":[]}))
    else {
        panic!("chips")
    };
    assert!(tabs.line);
    assert!(!select(props).line);
}

#[test]
fn a_select_without_a_value_shows_its_first_option_and_a_value_nobody_has_shows_itself() {
    let options = json!([{"value":"a","label":"Alpha"},{"value":"b","label":"Beta"}]);
    let first = select(json!({"options":options}));
    assert_eq!((first.current(), first.shown()), (Some("a"), "Alpha"));
    let unknown = select(json!({"options":options,"value":"zzz"}));
    assert_eq!(unknown.shown(), "zzz");
    let empty = select(json!({}));
    assert_eq!((empty.current(), empty.shown()), (None, ""));
}

#[test]
fn a_select_is_bounded_and_its_bad_handler_is_none() {
    // One label too long: all of them would be more than a page may send.
    let label = |n: usize| if n == 0 { "x".repeat(MAX_TEXT_CHARS * 2) } else { "x".into() };
    let many: Vec<Value> = (0..MAX_OPTIONS * 2)
        .map(|n| json!({"value":n.to_string(),"label":label(n)}))
        .collect();
    let bounded = select(json!({"options":many,"onChange":"../../etc"}));
    assert_eq!(bounded.options.len(), MAX_OPTIONS);
    assert_eq!(bounded.options[0].label.chars().count(), MAX_TEXT_CHARS);
    assert_eq!(bounded.on_change, None);
}

#[test]
fn sizes_are_bounded() {
    let long = "x".repeat(MAX_TEXT_CHARS * 2);
    let parsed = tree(json!([{"id":1,"type":"#text","text":long}])).unwrap();
    assert_eq!(parsed.text().chars().count(), MAX_TEXT_CHARS);

    let many: Vec<Value> = (0..=MAX_NODES)
        .map(|id| json!({"id":id,"type":"#text","text":"a"}))
        .collect();
    assert_eq!(tree(Value::Array(many)), Err(TreeError::TooManyNodes));

    let mut deep = json!([]);
    for id in 0..=MAX_DEPTH {
        deep = json!([{"id":id,"type":"Stack","props":{},"children":deep}]);
    }
    assert_eq!(tree(deep), Err(TreeError::TooDeep));

    let huge = format!(
        r##"{{"id":0,"type":"#root","children":[{{"id":1,"type":"#text","text":"{}"}}]}}"##,
        "x".repeat(MAX_JSON_BYTES)
    );
    assert_eq!(Tree::parse(&huge), Err(TreeError::TooLarge));
}

/// A long chat came to over 5,000 nodes and its page was refused whole.
#[test]
fn a_page_of_20000_nodes_is_taken_and_one_more_is_refused() {
    let nodes = |count: usize| -> Value {
        Value::Array((0..count).map(|id| json!({"id":id,"type":"#text","text":"a"})).collect())
    };
    assert!(tree(nodes(20_000)).is_ok());
    assert_eq!(tree(nodes(20_001)), Err(TreeError::TooManyNodes));
}

/// A paste into the chat's message box over 20,000 characters lost its tail.
#[test]
fn a_text_field_keeps_200000_characters_of_its_value_and_cuts_the_rest() {
    let value = |len: usize| match parse_one(
        json!({"id":1,"type":"Textarea","props":{"value":"x".repeat(len)},"children":[]}),
    ) {
        Node::Input(input) => input.value.chars().count(),
        other => panic!("{other:?}"),
    };
    assert_eq!(value(200_000), 200_000);
    assert_eq!(value(200_001), 200_000);
}

#[test]
fn what_is_not_a_tree_is_refused() {
    for json in [
        "",
        "[]",
        "null",
        r#"{"id":0,"type":"Page"}"#,
        r##"{"type":"#root"}"##,
    ] {
        assert!(Tree::parse(json).is_err(), "{json}");
    }
}

#[test]
fn graph_windows_preserve_geometry_and_reject_oversized_or_malformed_data() {
    let mut props = serde_json::json!({ "total": 10000, "lanes": 2, "selected": -1, "offset": 5000,
        "rows": [{"hash":"abc", "subject":"x".repeat(3000), "author":"Ada", "date":"2026-11-06", "refs":["H:main"], "lane":1, "color":2, "merge":true, "lines":[0,1,0,2,1,1,1,2]}]
    }).as_object().unwrap().clone();
    let parsed = graph(1, &props).unwrap();
    assert_eq!(
        parsed.rows[0].subject.len(),
        3000,
        "graph data is not generic truncated text"
    );
    assert_eq!(parsed.rows[0].lines, [0, 1, 0, 2, 1, 1, 1, 2]);
    assert!(parsed.rows[0].merge);
    let row = props["rows"][0].clone();
    props.insert("rows".into(), serde_json::json!(vec![row.clone(); 257]));
    assert!(graph(1, &props).is_err());
    props.insert("rows".into(), serde_json::json!([row]));
    props["rows"][0]["lines"] = serde_json::json!([0, 1, 3, 0]);
    assert!(graph(1, &props).is_err());
    props["rows"][0]["lines"] = serde_json::json!([0, 1, 0, 0]);
    props["rows"][0]["subject"] = serde_json::json!("x".repeat(4097));
    assert!(graph(1, &props).is_err());
}
fn svg(props: Value) -> Option<Svg> {
    match tree(json!([{"id":1,"type":"Svg","props":props,"children":[]}]))
        .unwrap()
        .children
        .pop()
    {
        Some(Node::Svg(drawing)) => Some(drawing),
        None => None,
        Some(other) => panic!("an svg, not {other:?}"),
    }
}

#[test]
fn an_svg_is_drawn_from_markup_the_app_writes_from_its_checked_shapes() {
    let drawing = svg(json!({
        "viewBox":"0 0 16 16","size":18,"tone":"warn","label":"Epic",
        "fill":"none","stroke":"currentColor","strokeWidth":"1.4","strokeLinecap":"round",
        "shapes":[
            ["rect",{"x":"2.5","y":2.5,"width":11,"height":"11","rx":2.5}],
            ["path",{"d":"M9 1.8 3.5 9H8l-1 5.2L12.5 7H8Z","fillRule":"evenodd"}],
            ["g",{"opacity":0.3},[["circle",{"cx":8,"cy":8,"r":2}],["line",{"x1":0,"y1":0,"x2":-4,"y2":4}]]],
            ["polygon",{"points":"0,0 4,0 4,4"}]]
    }))
    .unwrap();
    assert_eq!(
        (drawing.size, drawing.tone, drawing.label.as_deref()),
        (18.0, Some(Tone::Warn), Some("Epic"))
    );
    assert_eq!(
        drawing.markup,
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">"#,
            r#"<rect x="2.5" y="2.5" width="11" height="11" rx="2.5"/>"#,
            r#"<path d="M9 1.8 3.5 9H8l-1 5.2L12.5 7H8Z" fill-rule="evenodd"/>"#,
            r#"<g opacity="0.3"><circle cx="8" cy="8" r="2"/><line x1="0" y1="0" x2="-4" y2="4"/></g>"#,
            r#"<polygon points="0,0 4,0 4,4"/>"#,
            "</svg>"
        )
    );
    // Without a size it is 16 points, and a size past an icon's is cut to 64.
    let plain = |props: Value| svg(props).unwrap();
    assert_eq!(plain(json!({"viewBox":"0 0 24 24","shapes":[]})).size, 16.0);
    assert_eq!(
        plain(json!({"viewBox":"0,0,24,24","size":1e9,"shapes":[]})).size,
        64.0
    );
}

#[test]
fn an_icon_named_for_an_ai_provider_is_drawn_and_an_unknown_name_is_left_out() {
    let icon = |name: &str| tree(json!([{"id":1,"type":"Icon","props":{"name":name},"children":[]}])).unwrap().children.pop();
    for (name, want) in [("claude", IconName::Claude), ("antigravity", IconName::Antigravity), ("opencode", IconName::Opencode), ("codex", IconName::Codex), ("cursor", IconName::Cursor), ("grok", IconName::Grok)] {
        assert!(matches!(icon(name), Some(Node::Icon(drawn)) if drawn.name == want), "{name}");
    }
    assert!(icon("gemini").is_none());
}

#[test]
fn an_svg_with_no_shape_tone_is_one_layer_written_as_before() {
    let drawing = svg(json!({
        "viewBox":"0 0 16 16","tone":"info","fill":"none","stroke":"currentColor",
        "shapes":[["circle",{"cx":8,"cy":8,"r":6}],["path",{"d":"M0 0h1"}]]
    }))
    .unwrap();
    assert_eq!(
        drawing.markup,
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor">"#,
            r#"<circle cx="8" cy="8" r="6"/><path d="M0 0h1"/></svg>"#
        )
    );
    assert!(drawing.toned.is_empty());
    assert_eq!(drawing.layers(), vec![(None, drawing.markup.as_str())]);
}

#[test]
fn an_svg_splits_into_a_layer_for_each_tone_its_shapes_have() {
    let drawing = svg(json!({
        "viewBox":"0 0 16 16","tone":"muted","fill":"none","stroke":"currentColor",
        "shapes":[
            ["circle",{"cx":8,"cy":8,"r":7,"tone":"danger"}],
            ["circle",{"cx":8,"cy":8,"r":5}],
            ["path",{"d":"M1 1h1","tone":"info"}],
            ["path",{"d":"M2 2h1","tone":"danger","opacity":0.5}]]
    }))
    .unwrap();
    let head = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor">"#;
    assert_eq!(drawing.markup, format!(r#"{head}<circle cx="8" cy="8" r="5"/></svg>"#));
    assert_eq!(
        drawing.toned,
        vec![
            (Tone::Danger, format!(r#"{head}<circle cx="8" cy="8" r="7"/><path d="M2 2h1" opacity="0.5"/></svg>"#)),
            (Tone::Info, format!(r#"{head}<path d="M1 1h1"/></svg>"#)),
        ]
    );
    let layers = drawing.layers();
    assert_eq!(layers.iter().map(|(tone, _)| *tone).collect::<Vec<_>>(), [None, Some(Tone::Danger), Some(Tone::Info)]);
    // With every shape toned, the Svg's own layer is empty and not drawn.
    let all = svg(json!({"viewBox":"0 0 16 16","shapes":[["path",{"d":"M1 1h1","tone":"warn"}]]})).unwrap();
    assert_eq!(all.layers().iter().map(|(tone, _)| *tone).collect::<Vec<_>>(), [Some(Tone::Warn)]);
    assert!(!all.markup.contains("<path"));
}

#[test]
fn a_shape_tone_the_app_does_not_know_or_in_a_group_leaves_the_svg_out() {
    let with = |shapes: Value| json!({"viewBox":"0 0 16 16","shapes":shapes});
    for refused in [
        with(json!([["path",{"d":"M0 0h1","tone":"purple"}]])),
        with(json!([["path",{"d":"M0 0h1","tone":3}]])),
        with(json!([["g",{},[["path",{"d":"M0 0h1","tone":"info"}]]]])),
        with(json!([["g",{},[["g",{"tone":"info"},[["path",{"d":"M0 0h1"}]]]]]])),
    ] {
        assert_eq!(svg(refused.clone()), None, "{refused}");
    }
    // A top-level group is a shape of the top level: its tone is the whole group's.
    let group = svg(with(json!([["g",{"tone":"info"},[["path",{"d":"M0 0h1"}]]]]))).unwrap();
    assert_eq!(group.toned.len(), 1);
    assert!(group.toned[0].1.contains("<g><path d=\"M0 0h1\"/></g>"));
}

#[test]
fn the_limits_of_an_svg_hold_across_its_layers() {
    let with = |shapes: Vec<Value>| json!({"viewBox":"0 0 16 16","shapes":shapes});
    let toned = |n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| {
                let tone = ["info", "warn", "danger"][i % 3];
                json!(["path",{"d":"M0 0h1","tone":tone}])
            })
            .collect()
    };
    assert!(svg(with(toned(svg::MAX_SHAPES))).is_some());
    assert_eq!(svg(with(toned(svg::MAX_SHAPES + 1))), None);
    // Each layer is under the markup limit alone, together they are over it.
    let long = |tone: &str| json!(["path",{"d":format!("M0 0{}", " h1".repeat(svg::MAX_MARKUP_BYTES / 6)),"tone":tone}]);
    assert!(svg(with(vec![long("info")])).is_some());
    assert_eq!(svg(with(vec![long("info"), long("warn")])), None);
}

#[test]
fn an_svg_with_anything_the_app_does_not_draw_is_left_out() {
    let with = |shapes: Value| json!({"viewBox":"0 0 16 16","shapes":shapes});
    let mut nested = json!([["path",{"d":"M0 0h1"}]]);
    for _ in 0..5 {
        nested = json!([["g", {}, nested]]);
    }
    let many: Vec<Value> = (0..=svg::MAX_SHAPES)
        .map(|_| json!(["path",{"d":"M0 0h1"}]))
        .collect();
    // At the limits, it is drawn: what is left out below is left out for the one thing wrong with it.
    let mut deepest = json!([["path",{"d":"M0 0h1"}]]);
    for _ in 0..4 {
        deepest = json!([["g", {}, deepest]]);
    }
    let most = Value::Array(many[1..].to_vec());
    for drawn in [
        with(json!([["path",{"d":"M0 0h1"}]])),
        with(deepest),
        with(most),
    ] {
        assert!(svg(drawn.clone()).is_some(), "{drawn}");
    }
    for refused in [
        // Elements that load files, fonts or styles, and attributes outside the allowlist.
        with(json!([["image",{"href":"/etc/passwd","width":16,"height":16}]])),
        with(json!([["text",{"x":0,"y":0},[]]])),
        with(json!([["style", {}]])),
        with(json!([["use",{"href":"#a"}]])),
        with(json!([["path",{"d":"M0 0h1","href":"x"}]])),
        with(json!([["path",{"d":"M0 0h1","style":"fill:red"}]])),
        with(json!([["path",{"d":"M0 0h1","transform":"scale(9)"}]])),
        with(json!([["rect",{"d":"M0 0h1"}]])),
        // Values that aren't what the attribute takes, or would end it.
        with(json!([["path",{"d":"M0 0\" onload=\"x"}]])),
        with(json!([["path",{"d":"M0 0<script>"}]])),
        with(json!([["polygon",{"points":"0,0 M 4,4"}]])),
        with(json!([["path",{"d":"M0 0h1","fill":"red"}]])),
        with(json!([["path",{"d":"M0 0h1","stroke":"url(#paint)"}]])),
        with(json!([["path",{"d":"M0 0h1","strokeLinecap":"pointy"}]])),
        with(json!([["rect",{"width":-1}]])),
        with(json!([["rect",{"width":"10px"}]])),
        with(json!([["rect",{"x":"NaN"}]])),
        with(json!([["rect",{"x":1e9}]])),
        with(json!([["rect",{"x":true}]])),
        with(json!([["g",{"opacity":2}]])),
        // Shapes that aren't shapes, or hold shapes when only a g does.
        with(json!([["path",{"d":"M0 0h1"},[["path",{"d":"M0 0h1"}]]]])),
        with(json!([[7, {}]])),
        with(json!([["path"]])),
        with(json!(["path"])),
        with(json!({"path":{}})),
        json!({"viewBox":"0 0 16 16"}),
        // Over the limits.
        with(Value::Array(many)),
        with(nested),
        with(json!([["path",{"d":"M0 0".repeat(svg::MAX_MARKUP_BYTES)}]])),
        // A view box that isn't four numbers of a square.
        json!({"shapes":[]}),
        json!({"viewBox":"0 0 16","shapes":[]}),
        json!({"viewBox":"0 0 16 8","shapes":[]}),
        json!({"viewBox":"0 0 0 0","shapes":[]}),
        json!({"viewBox":"0 0 1e9 1e9","shapes":[]}),
        json!({"viewBox":"a b c d","shapes":[]}),
        json!({"viewBox":"0 0 16 16","fill":"blue","shapes":[]}),
    ] {
        assert_eq!(svg(refused.clone()), None, "{refused}");
    }
}

#[test]
fn parses_a_split_a_scroll_a_bar_and_a_dot_with_a_colour() {
    let parsed = tree(json!([
        {"id":1,"type":"Split","props":{"defaultSize":320},"children":[
            {"id":2,"type":"Slot","props":{"name":"start"},"children":[
                {"id":3,"type":"Bar","props":{"edge":"bottom","gap":"xs"},"children":[{"id":4,"type":"#text","text":"Head"}]},
                {"id":5,"type":"Scroll","props":{},"children":[{"id":6,"type":"Dot","props":{"color":1122867},"children":[]}]}]},
            {"id":7,"type":"Slot","props":{"name":"end"},"children":[{"id":8,"type":"Dot","props":{"color":99999999},"children":[]}]}]}
    ]))
    .unwrap();
    let Node::Split(split) = &parsed.children[0] else {
        panic!("a split")
    };
    assert_eq!(split.size, 320.0);
    let (Node::Bar(bar), Node::Scroll(scroll)) = (&split.start[0], &split.start[1]) else {
        panic!("a bar over a scroll")
    };
    assert_eq!((bar.edge, bar.gap), (Edge::Bottom, Gap::Xs));
    assert!(matches!(
        &scroll.children[0],
        Node::Dot(Dot {
            color: Some(0x112233),
            ..
        })
    ));
    // A colour that isn't one is no colour.
    assert!(matches!(&split.end[0], Node::Dot(Dot { color: None, .. })));
    // The fixed pane is the start one, always shown, unless the page says otherwise.
    assert!(!split.fixed_end && split.collapse_below.is_none() && !split.pinned);
}

#[test]
fn parses_a_split_whose_fixed_pane_is_on_the_right_and_folds_when_narrow() {
    let parsed = tree(json!([
        {"id":1,"type":"Split","props":{"defaultSize":260,"side":"end","collapseBelow":1100,"pinned":true},"children":[]},
        {"id":2,"type":"Split","props":{"side":"start","collapseBelow":-5,"gap":"l"},"children":[]},
        {"id":3,"type":"Split","props":{"side":"end","collapseBelow":"wide","gap":"huge"},"children":[]}
    ]))
    .unwrap();
    let splits: Vec<&Split> = parsed
        .children
        .iter()
        .map(|node| match node {
            Node::Split(split) => split,
            _ => panic!("a split"),
        })
        .collect();
    assert_eq!(
        (splits[0].size, splits[0].fixed_end, splits[0].collapse_below, splits[0].pinned),
        (260.0, true, Some(1100.0), true)
    );
    // Only "end" moves the pane, and a threshold that is no positive number is none.
    assert_eq!((splits[1].fixed_end, splits[1].collapse_below), (false, None));
    assert_eq!((splits[2].fixed_end, splits[2].collapse_below), (true, None));
    // Room at the divider only when asked for, and a gap it doesn't know is none.
    assert_eq!((splits[0].gap, splits[1].gap, splits[2].gap), (Gap::None, Gap::L, Gap::None));
}

#[test]
fn parses_a_dialog_with_its_title_width_and_close_and_bounds_its_width() {
    let parsed = tree(json!([
        {"id":1,"type":"Dialog","props":{"title":"Plugins","width":640,"onClose":"1:onClose"},"children":[
            {"id":2,"type":"Text","props":{},"children":[{"id":3,"type":"#text","text":"Inside"}]}]},
        {"id":4,"type":"Dialog","props":{"width":99999,"onClose":"no handler"},"children":[]},
        {"id":5,"type":"Dialog","props":{"width":-3},"children":[]}
    ]))
    .unwrap();
    let dialogs: Vec<&Dialog> = parsed
        .children
        .iter()
        .map(|node| match node {
            Node::Dialog(dialog) => dialog,
            _ => panic!("a dialog"),
        })
        .collect();
    assert_eq!(
        (dialogs[0].title.as_str(), dialogs[0].width, dialogs[0].on_close.as_deref()),
        ("Plugins", 640.0, Some("1:onClose"))
    );
    assert_eq!(plain_text(&parsed.children[..1]), "Inside");
    // A width past the bounds is held to them, and a close that isn't a handler is none.
    assert_eq!((dialogs[1].width, dialogs[1].on_close.as_deref()), (1_000.0, None));
    assert_eq!(dialogs[2].width, 280.0);
}

#[test]
fn a_web_view_loads_only_web_addresses_and_takes_each_command_by_its_token() {
    let parsed = tree(json!([
        {"id":1,"type":"WebView","props":{"name":"main","url":"https://example.com/","onState":"1:state","fill":true,
            "command":{"action":"load","url":"http://localhost:5173/","token":3}}},
        {"id":2,"type":"WebView","props":{"name":"x".repeat(65),"url":"file:///etc/passwd","keepData":false,"height":9000,
            "command":{"action":"load","url":"javascript:alert(1)","token":4}}},
        {"id":3,"type":"WebView","props":{"name":"b","url":"data:text/html,hi","command":{"action":"back","token":1}}},
        {"id":4,"type":"WebView","props":{"name":"c","url":"about:blank","command":{"action":"reload"}}}
    ]))
    .unwrap();
    let web = |at: usize| match &parsed.children[at] {
        Node::WebView(web) => web.clone(),
        other => panic!("not a web view: {other:?}"),
    };
    assert_eq!(
        web(0),
        WebView {
            id: 1,
            name: "main".into(),
            url: Some("https://example.com/".into()),
            commands: vec![WebCommand { go: WebGo::Load("http://localhost:5173/".into()), token: 3 }],
            keep_data: true,
            partition: String::new(),
            height: 400.0,
            fill: true,
            on_state: Some("1:state".into()),
            on_result: None,
            hidden: false,
            live: false,
            popup: None,
            on_popup: None,
            on_close: None,
            on_download: None,
        }
    );
    let scripted = tree(json!([
        {"id":1,"type":"WebView","props":{"name":"a","onResult":"1:result","command":{"action":"eval","script":"return document.title","token":1}}},
        {"id":2,"type":"WebView","props":{"name":"b","command":{"action":"eval","script":"return 1","world":"page","token":2}}},
        {"id":3,"type":"WebView","props":{"name":"c","command":{"action":"snapshot","token":3}}},
        {"id":4,"type":"WebView","props":{"name":"d","command":{"action":"eval","script":"x".repeat(256 * 1024 + 1),"token":4}}}
    ]))
    .unwrap();
    let go = |at: usize| match &scripted.children[at] {
        Node::WebView(web) => (web.commands.first().cloned().map(|command| command.go), web.on_result.clone()),
        other => panic!("not a web view: {other:?}"),
    };
    assert_eq!(go(0), (Some(WebGo::Eval { script: "return document.title".into(), page: false }), Some("1:result".into())), "in a world of the plugin's own unless it asks for the page's");
    assert_eq!(go(1).0, Some(WebGo::Eval { script: "return 1".into(), page: true }));
    assert_eq!(go(2).0, Some(WebGo::Snapshot(WebShot::default())));
    assert_eq!(go(3).0, None, "a script past 256 KB isn't run");
    let answered = tree(json!([
        {"id":1,"type":"WebView","props":{"name":"a","command":{"action":"dialog","accept":true,"text":"Ana","token":1}}},
        {"id":2,"type":"WebView","props":{"name":"b","command":{"action":"dialog","token":2}}},
        {"id":3,"type":"WebView","props":{"name":"c","command":{"action":"logs","token":3}}}
    ]))
    .unwrap();
    let go = |at: usize| match &answered.children[at] {
        Node::WebView(web) => web.commands.first().cloned().map(|command| command.go),
        other => panic!("not a web view: {other:?}"),
    };
    assert_eq!(go(0), Some(WebGo::Dialog { accept: true, text: Some("Ana".into()) }));
    assert_eq!(go(1), None, "a dialog's answer says OK or Cancel");
    assert_eq!(go(2), Some(WebGo::Logs));
    // An extension's button by the id Wings gave it: never a path, or more than a key's length.
    let buttons = tree(json!([
        {"id":1,"type":"WebView","props":{"name":"a","command":{"action":"extension","id":"18f2a9c0b1","token":1}}},
        {"id":2,"type":"WebView","props":{"name":"b","command":{"action":"extension","id":"../../etc","token":2}}},
        {"id":3,"type":"WebView","props":{"name":"c","command":{"action":"extension","id":"e".repeat(65),"token":3}}},
        {"id":4,"type":"WebView","props":{"name":"d","command":{"action":"extension","token":4}}}
    ]))
    .unwrap();
    let go = |at: usize| match &buttons.children[at] {
        Node::WebView(web) => web.commands.first().cloned().map(|command| command.go),
        other => panic!("not a web view: {other:?}"),
    };
    assert_eq!((go(0), go(1), go(2), go(3)), (Some(WebGo::Extension("18f2a9c0b1".into())), None, None, None));
    // A file or a script never loads, by the start address or a command; a name too long to be a key is none.
    let refused = web(1);
    assert_eq!((refused.name.as_str(), refused.url, refused.commands, refused.keep_data, refused.height), ("", None, vec![], false, 4000.0));
    assert_eq!((web(2).url, web(2).commands), (None, vec![WebCommand { go: WebGo::Back, token: 1 }]));
    // A command without a token would run on every tree, so it is none.
    assert_eq!((web(3).url.as_deref(), web(3).commands), (Some("about:blank"), vec![]));
    assert_eq!(web_address(" HTTPS://Example.com "), Some("HTTPS://Example.com".into()));
    // A control character would end the address early in some parser along the way.
    assert_eq!(web_address("https://a.com/\u{7}"), None);
}

#[test]
fn parses_a_terminal_and_a_text_that_asks_for_links() {
    let parsed = tree(json!([
        {"id":1,"type":"Terminal","props":{"pane":"12","height":5000}},
        {"id":2,"type":"Terminal","props":{"pane":"x".repeat(21)}},
        {"id":6,"type":"Terminal","props":{"pane":"3","fill":true}},
        {"id":3,"type":"Text","props":{"links":true},"children":[{"id":4,"type":"#text","text":"See ABC-12"}]},
        {"id":5,"type":"Stack","props":{"links":true},"children":[]}
    ]))
    .unwrap();
    assert_eq!(parsed.children[0], Node::Terminal(Terminal { id: 1, pane: "12".into(), height: 800.0, fill: false }));
    assert_eq!(parsed.children[1], Node::Terminal(Terminal { id: 2, pane: String::new(), height: 220.0, fill: false }));
    assert_eq!(parsed.children[2], Node::Terminal(Terminal { id: 6, pane: "3".into(), height: 220.0, fill: true }));
    assert!(matches!(&parsed.children[3], Node::Text(text) if text.links));
    assert!(matches!(&parsed.children[4], Node::Stack(stack) if stack.links));
}

#[test]
fn parses_an_opened_tab_by_its_tab_with_a_height_and_a_fill() {
    let parsed = tree(json!([
        {"id":1,"type":"OpenedTab","props":{"tab":"12","height":5000}},
        {"id":2,"type":"OpenedTab","props":{"tab":"x".repeat(21)}},
        {"id":3,"type":"OpenedTab","props":{"tab":"3","fill":true}}
    ]))
    .unwrap();
    assert_eq!(parsed.children[0], Node::OpenedTab(OpenedTab { id: 1, tab: "12".into(), height: 2000.0, fill: false }));
    assert_eq!(parsed.children[1], Node::OpenedTab(OpenedTab { id: 2, tab: String::new(), height: 220.0, fill: false }));
    assert_eq!(parsed.children[2], Node::OpenedTab(OpenedTab { id: 3, tab: "3".into(), height: 220.0, fill: true }));
}

#[test]
fn a_sheet_has_a_title_a_description_a_header_and_a_body_and_hears_its_close() {
    let parsed = tree(json!([{"id":1,"type":"Sheet","props":{"onClose":"1:onClose"},"children":[
        slot("title", json!([{"id":3,"type":"#text","text":"Past sessions"}])),
        slot("description", json!([{"id":4,"type":"#text","text":"In shop."}])),
        slot("header", json!([{"id":5,"type":"SearchField","props":{"label":"Search"}}])),
        text(6, "Fix the checkout"),
        text(7, "Split the cart")
    ]}]))
    .unwrap();
    let Node::Sheet(sheet) = &parsed.children[0] else { panic!("a sheet") };
    assert_eq!(sheet.on_close.as_deref(), Some("1:onClose"));
    assert_eq!((plain_text(&sheet.title), plain_text(&sheet.description)), ("Past sessions".into(), "In shop.".into()));
    assert!(matches!(sheet.header.as_slice(), [Node::SearchField(_)]));
    assert_eq!(sheet.body.len(), 2);
    // What a reader would see has its title, so a page that waits on it finds it.
    assert_eq!(parsed.text(), "Past sessions In shop. Fix the checkoutSplit the cart");
}

/// A shortcut the app or a text field answers to is dropped, so the page's button can't take it away from them.
#[test]
fn a_buttons_shortcut_is_kept_only_when_no_app_or_text_key_has_it() {
    let shortcut = |value: &str| {
        let parsed = tree(json!([button(json!({"shortcut": value, "onClick": "2:onClick"}))])).unwrap();
        let Node::Button(button) = &parsed.children[0] else { panic!("a button") };
        button.shortcut.clone()
    };
    let kept = shortcut("Cmd-Shift-P").expect("a free shortcut is kept");
    assert_eq!((kept.canonical(), kept.aria()), ("shift-cmd-p".into(), "Shift+Meta+P".into()));
    assert!(shortcut("cmd-alt-b").is_some() && shortcut("cmd-shift-[").is_some());
    // Enter takes Shift or Alt on top of Cmd: Cmd-Shift-Enter is a key a page may use.
    let enter = shortcut("Cmd-Shift-Enter").expect("Cmd-Shift-Enter is kept");
    assert_eq!((enter.canonical(), enter.aria()), ("shift-cmd-enter".into(), "Shift+Meta+Enter".into()));
    assert_eq!(enter.label(), if cfg!(target_os = "macos") { "⇧⌘↩" } else { "Shift+Super+Enter" });
    assert!(shortcut("cmd-alt-enter").is_some());
    for refused in [
        // The app's: quit, close, new tab, settings, tab by number, font size, the sidebar, the palette.
        "cmd-q", "cmd-w", "cmd-t", "cmd-n", "cmd-,", "cmd-3", "cmd-=", "cmd--", "cmd-0", "cmd-b", "cmd-k",
        "cmd-shift-d", "ctrl-shift-t",
        // A text field's.
        "cmd-a", "cmd-z", "cmd-shift-z",
        // Plain keys and keys that move a caret belong to what has the keyboard.
        "p", "shift-p", "cmd-left", "cmd-enter", "cmd-backspace",
        // Enter alone, or with only Cmd, Ctrl or Shift, belongs to the message box.
        "enter", "shift-enter", "ctrl-enter", "ctrl-shift-enter", "cmd-shift-return",
        // Not a key.
        "cmd-", "cmd-shift", "hyper-p", "",
    ] {
        assert_eq!(shortcut(refused), None, "{refused:?} was kept");
    }
}

#[test]
fn a_page_that_sizes_its_own_text_names_its_handler() {
    let parsed = tree(json!([{"id":1,"type":"Page","props":{"onTextScale":"1:onTextScale"},"children":[]}])).unwrap();
    let Node::Page(page) = &parsed.children[0] else { panic!("a page") };
    assert_eq!(page.on_text_scale.as_deref(), Some("1:onTextScale"));
}

#[test]
fn a_page_asks_for_a_shader_behind_it_old_names_give_one_and_any_other_backdrop_is_its_plain_ground() {
    use crate::gradients::{Preset, RETIRED_GRADIENTS};
    let backdrop = |props: Value| {
        let parsed = tree(json!([{"id":1,"type":"Page","props":props,"children":[]}])).unwrap();
        let Node::Page(page) = &parsed.children[0] else { panic!("a page") };
        page.backdrop
    };
    for (name, preset) in [
        ("ember", Preset::Ember),
        ("ink", Preset::Ink),
        ("contour", Preset::Contour),
        ("dither", Preset::Dither),
        ("sunrise", Preset::Sunrise),
        ("low-mist", Preset::LowMist),
        ("marble", Preset::Marble),
        ("terraces", Preset::Terraces),
        ("ember-pixels", Preset::EmberPixels),
    ] {
        assert_eq!(backdrop(json!({"backdrop": format!("gradient:{name}")})), Some(Backdrop::Gradient(preset)), "{name}");
    }
    // Every pixel backdrop of an older plugin or a saved setting is Dither dusk, an unknown pattern too.
    for name in [
        "pixels", "pixels:rain", "pixels:checker", "pixels:embers", "pixels:mono", "pixels:ocean", "pixels:meadow", "pixels:dusk",
        "pixels:blocks", "pixels:bayer", "pixels:grain", "pixels:grain-lagoon", "pixels:snow",
    ] {
        assert_eq!(backdrop(json!({"backdrop": name})), Some(Backdrop::Gradient(Preset::Dither)), "{name}");
    }
    // Every old gradient is Ember haze.
    for name in RETIRED_GRADIENTS {
        assert_eq!(backdrop(json!({"backdrop": format!("gradient:{name}")})), Some(Backdrop::Gradient(Preset::Ember)), "{name}");
    }
    // A gradient no Wings ever drew gets the plain ground: the dropped moire.
    assert_eq!(backdrop(json!({"backdrop":"gradient:moire"})), None);
    assert_eq!(backdrop(json!({"backdrop":"gradient:aurora"})), None);
    assert_eq!(backdrop(json!({"backdrop":"gradient:"})), None);
    assert_eq!(backdrop(json!({"backdrop":"halo"})), None);
    assert_eq!(backdrop(json!({"backdrop":"glow"})), None);
    assert_eq!(backdrop(json!({"backdrop":3})), None);
    assert_eq!(backdrop(json!({})), None);
}

fn slot_text(id: u64, name: &str, text: &str) -> Value {
    json!({"id":id,"type":"Slot","props":{"name":name},"children":[{"id":id + 1,"type":"#text","text":text}]})
}

/// The row a `ListRow` lays out: the lead's box, then the title over the detail, then what trails.
fn row_line(node: &Node) -> &Row {
    let children = match node {
        Node::ListButton(item) => &item.button.children,
        Node::Stack(stack) => &stack.children,
        _ => panic!("a list button or a stack"),
    };
    let [Node::Row(line)] = children.as_slice() else { panic!("one row") };
    line
}

#[test]
fn a_list_row_with_a_click_is_a_list_button_and_one_without_sits_in_its_inset() {
    let lead = json!({"id":20,"type":"Slot","props":{"name":"lead"},"children":[{"id":21,"type":"Spinner","props":{}}]});
    let trailing = json!({"id":30,"type":"Slot","props":{"name":"trailing"},"children":[button(json!({}))]});
    let parsed = tree(json!([
        {"id":1,"type":"ListRow","props":{"onClick":"1:onClick","title":"Open it"},"children":[lead, slot_text(10, "title", "Build"), slot_text(12, "detail", "Done · 2s"), trailing]},
        {"id":40,"type":"ListRow","props":{},"children":[slot_text(41, "title", "Earlier")]},
        // A disabled one takes no click: it is drawn as one without.
        {"id":50,"type":"ListRow","props":{"onClick":"50:onClick","disabled":true},"children":[slot_text(51, "title", "Off")]},
    ]))
    .unwrap();
    let Node::ListButton(clickable) = &parsed.children[0] else { panic!("a list button") };
    assert_eq!((clickable.button.on_click.as_deref(), clickable.button.title.as_deref()), (Some("1:onClick"), Some("Open it")));
    let line = row_line(&parsed.children[0]);
    assert!(line.grow, "it takes the button's width, so what trails sits at its end");
    let [Node::Stack(lead), Node::Stack(words), Node::Button(_)] = line.children.as_slice() else { panic!("lead, words, trailing: {line:?}") };
    assert_eq!(lead.width, Some(16.0));
    assert!(words.grow);
    assert_eq!(plain_text(&words.children), "BuildDone · 2s");
    // Beside a control the words keep part of the row, and a control too wide for the rest goes under them.
    assert!(line.wrap && words.min_share == Some(0.4), "{line:?}");
    for plain in &parsed.children[1..] {
        let Node::Stack(inset) = plain else { panic!("a stack") };
        assert!(inset.inset && !inset.grow);
        // No lead: the title is the row's first part, at the inset's edge.
        assert!(matches!(row_line(plain).children.as_slice(), [Node::Stack(words)] if words.width.is_none() && words.min_share.is_none()));
        assert!(!row_line(plain).wrap, "nothing trails, so nothing goes under");
    }
}

#[test]
fn a_stack_keeps_the_least_width_it_asks_for_within_a_cap() {
    let least = |width: serde_json::Value| {
        let Node::Stack(stack) = parse_one(json!({ "id": 1, "type": "Stack", "props": { "grow": true, "minWidth": width }, "children": [] })) else { panic!("a stack") };
        stack.min_width
    };
    assert_eq!([least(json!(250)), least(json!(-4)), least(json!(99_999)), least(json!("wide"))], [Some(250.0), None, Some(2_000.0), None]);
}

/// Rows that are one `Card` have an edge of their own, so the heading and description line up with it.
#[test]
fn a_section_of_one_card_lines_its_heading_up_with_the_card() {
    let parsed = tree(json!([{"id":1,"type":"Section","props":{},"children":[
        slot_text(2, "title", "Entries"),
        slot_text(4, "description", "What ran."),
        {"id":6,"type":"Card","props":{},"children":[]},
    ]}]))
    .unwrap();
    let Node::Stack(section) = &parsed.children[0] else { panic!("a stack") };
    let [Node::Stack(head), Node::Stack(about), Node::Stack(rows)] = section.children.as_slice() else { panic!("{section:?}") };
    assert!(!head.inset && !about.inset);
    assert!(matches!(rows.children.as_slice(), [Node::Card(_)]));
}

#[test]
fn a_section_puts_its_heading_and_description_in_the_rows_inset_and_its_rows_under_them() {
    let parsed = tree(json!([{"id":1,"type":"Section","props":{},"children":[
        slot_text(2, "title", "Subagents"),
        slot_text(4, "description", "What this session started."),
        {"id":6,"type":"ListRow","props":{"onClick":"6:onClick"},"children":[slot_text(7, "title", "Explore")]},
    ]}]))
    .unwrap();
    let Node::Stack(section) = &parsed.children[0] else { panic!("a stack") };
    assert_eq!((section.id, section.gap), (1, Gap::Xs));
    let [Node::Stack(head), Node::Stack(about), Node::Stack(rows)] = section.children.as_slice() else { panic!("{section:?}") };
    assert!(head.inset && matches!(head.children.as_slice(), [Node::Heading(heading)] if plain_text(&heading.children) == "Subagents"));
    assert!(about.inset && about.measure.is_some() && about.max_width.is_none(), "read at a measure, not centred");
    assert!(matches!(about.children.as_slice(), [Node::Text(text)] if text.tone == Some(Tone::Muted) && text.size == TextSize::Small));
    assert_eq!(rows.gap, Gap::None);
    assert!(matches!(rows.children.as_slice(), [Node::ListButton(_)]));
    // Without a description there is no line for one.
    let bare = tree(json!([{"id":1,"type":"Section","props":{},"children":[slot_text(2, "title", "Folders")]}])).unwrap();
    let Node::Stack(bare) = &bare.children[0] else { panic!("a stack") };
    assert_eq!(bare.children.len(), 2);
}

#[test]
fn a_collapsible_section_is_a_disclosure_with_its_heading_as_the_summary_and_its_rows_as_the_body() {
    let parsed = tree(json!([{"id":1,"type":"Section","props":{"collapsible":true,"open":false,"onOpenChange":"1:onOpenChange"},"children":[
        slot_text(2, "title", "Subagents · 4 running"),
        slot_text(4, "description", "What this session started."),
        {"id":6,"type":"ListRow","props":{},"children":[slot_text(7, "title", "Explore")]},
    ]}]))
    .unwrap();
    let Node::Disclosure(fold) = &parsed.children[0] else { panic!("{:?}", parsed.children) };
    assert_eq!((fold.id, fold.open, fold.section), (1, Some(false), true));
    assert_eq!(fold.on_open_change.as_deref(), Some("1:onOpenChange"));
    assert_eq!(plain_text(&fold.summary), "Subagents · 4 running");
    assert_eq!(fold.body.len(), 2, "the description, then the rows");
    // Without the flag the section is the plain stack, as an older page draws it.
    let plain = tree(json!([{"id":1,"type":"Section","props":{"open":false},"children":[slot_text(2, "title", "Folders")]}])).unwrap();
    assert!(matches!(plain.children[0], Node::Stack(_)));
}

#[test]
fn actions_put_the_dismissing_buttons_first_and_ghost_whatever_variant_they_came_in() {
    let parsed = tree(json!([{"id":1,"type":"Actions","props":{},"children":[
        {"id":5,"type":"Button","props":{"variant":"default"},"children":[{"id":6,"type":"#text","text":"Review"}]},
        {"id":3,"type":"Slot","props":{"name":"dismiss"},"children":[button(json!({"variant":"outline"}))]},
    ]}]))
    .unwrap();
    let Node::Actions(actions) = &parsed.children[0] else { panic!("actions") };
    let variants: Vec<_> = actions
        .children
        .iter()
        .map(|node| match node {
            Node::Button(button) => (plain_text(&button.children), button.variant),
            _ => panic!("a button"),
        })
        .collect();
    assert_eq!(variants, [("Go".to_owned(), Variant::Ghost), ("Review".to_owned(), Variant::Default)]);
}

#[test]
fn a_table_keeps_its_rows_and_the_words_of_each_cell() {
    let cell = |id: usize, words: &str| json!({"id":id,"type":"Text","props":{},"children":[{"id":id + 1,"type":"#text","text":words}]});
    let row = |id: usize, a: &str, b: &str| json!({"id":id,"type":"Row","props":{},"children":[cell(id + 10, a), cell(id + 20, b)]});
    let parsed = tree(json!([{"id":1,"type":"Table","props":{},"children":[row(100, "Name", "Count"), row(200, "alpha", "42")]}])).unwrap();
    let Node::Table(table) = &parsed.children[0] else { panic!("{:?}", parsed.children) };
    assert_eq!(table.children.len(), 2, "the header row and one row");
    assert_eq!(table.children.iter().map(|row| plain_text(std::slice::from_ref(row))).collect::<Vec<_>>(), ["NameCount", "alpha42"]);
}

#[test]
fn a_stack_keeps_its_room_above_and_a_code_block_its_scroll_and_a_text_its_looks() {
    let parsed = tree(json!([
        {"id":1,"type":"Stack","props":{"pt":8},"children":[]},
        {"id":2,"type":"Code","props":{"code":"x","scroll":true}},
        {"id":3,"type":"Text","props":{"italic":true,"strike":true},"children":[]},
        {"id":4,"type":"Code","props":{"code":"x"}},
    ]))
    .unwrap();
    assert!(matches!(&parsed.children[0], Node::Stack(stack) if stack.pt == Some(8.0)));
    assert!(matches!(&parsed.children[1], Node::Code(code) if code.scroll));
    assert!(matches!(&parsed.children[2], Node::Text(text) if text.italic && text.strike));
    assert!(matches!(&parsed.children[3], Node::Code(code) if !code.scroll), "a block wraps unless it asks to scroll");
}

/// A strip reads its tabs and group labels in order, with the handlers and tones it knows; a tab with no id, a stray
/// child and a tone it doesn't have are dropped or neutral, and a `Tab` outside a strip is nothing.
#[test]
fn a_tab_strip_reads_its_tabs_and_groups_in_order_with_its_handlers() {
    let strip = json!({"id":1,"type":"TabStrip","props":{"label":"Tabs","onSelect":"1:onSelect","onClose":"1:onClose","onNew":"1:onNew","onGroup":"nope"},"children":[
        {"id":2,"type":"TabGroup","props":{"id":"g","name":"Fix","tone":"warning","collapsed":true,"count":2}},
        {"id":3,"type":"Tab","props":{"id":"t1","title":"Sign in","url":"https://a.b","active":true,"loading":true,"group":"g"}},
        {"id":4,"type":"Tab","props":{"title":"no id"}},
        {"id":5,"type":"Text","props":{}},
        {"id":6,"type":"TabGroup","props":{"id":"h","name":"Other","tone":"pink"}},
        {"id":7,"type":"Slot","props":{"name":"actions"},"children":[{"id":8,"type":"Button","props":{"label":"Close"}}]}]});
    let Node::TabStrip(strip) = parse_one(strip) else { panic!("a strip") };
    assert_eq!((strip.label.as_str(), strip.on_select.as_deref(), strip.on_new.as_deref()), ("Tabs", Some("1:onSelect"), Some("1:onNew")));
    assert_eq!(strip.on_group, None, "a handler that isn't an id the page made is none");
    assert_eq!(
        strip.items,
        [
            TabItem::Group(TabGroup { id: "g".into(), name: "Fix".into(), tone: GroupTone::Warning, collapsed: true, count: 2 }),
            TabItem::Tab(Tab { id: "t1".into(), title: "Sign in".into(), url: "https://a.b".into(), active: true, loading: true, group: Some("g".into()) }),
            TabItem::Group(TabGroup { id: "h".into(), name: "Other".into(), tone: GroupTone::Neutral, collapsed: false, count: 0 }),
        ]
    );
    assert_eq!(strip.shown().count(), 2, "the collapsed group's tab is not shown");
    assert!(matches!(strip.actions.as_slice(), [Node::Button(_)]), "its buttons are nodes of its own: {:?}", strip.actions);
    assert!(tree(json!([{"id":9,"type":"Tab","props":{"id":"t"}}])).unwrap().children.is_empty());
}


/// What a `WebView`'s `command` makes of one command, or none for one it refuses.
fn web_go(command: serde_json::Value) -> Option<WebGo> {
    let parsed = tree(json!([{"id":1,"type":"WebView","props":{"name":"a","command":command}}])).unwrap();
    match &parsed.children[0] {
        Node::WebView(web) => web.commands.first().map(|command| command.go.clone()),
        other => panic!("not a web view: {other:?}"),
    }
}

/// A node takes the view made for a window its page opened by the number it heard, and hears windows, closing and
/// downloads only with a handler for each; a download command names a download and what to do, nothing else.
#[test]
fn a_web_view_takes_a_popups_view_hears_windows_and_downloads_and_acts_on_a_download_by_its_id() {
    let parsed = tree(json!([
        {"id":1,"type":"WebView","props":{"name":"tab-t2","url":"https://a.com/","popup":7,"onPopup":"1:popup","onClose":"1:close","onDownload":"1:download"}},
        {"id":2,"type":"WebView","props":{"name":"tab-t3","popup":"7"}}
    ]))
    .unwrap();
    let web = |at: usize| match &parsed.children[at] {
        Node::WebView(web) => web.clone(),
        other => panic!("not a web view: {other:?}"),
    };
    let (taken, plain) = (web(0), web(1));
    assert_eq!((taken.popup, taken.on_popup.as_deref(), taken.on_close.as_deref(), taken.on_download.as_deref()), (Some(7), Some("1:popup"), Some("1:close"), Some("1:download")));
    assert_eq!((plain.popup, plain.on_popup, plain.on_close, plain.on_download), (None, None, None, None), "a number only");
    assert_eq!(web_go(json!({"action":"download","do":"reveal","id":3,"token":1})), Some(WebGo::Download { id: 3, act: WebDownload::Reveal }));
    assert_eq!(web_go(json!({"action":"download","do":"open","id":3,"token":1})), Some(WebGo::Download { id: 3, act: WebDownload::Open }));
    assert_eq!(web_go(json!({"action":"download","do":"cancel","id":3,"token":1})), Some(WebGo::Download { id: 3, act: WebDownload::Cancel }));
    for refused in [json!({"action":"download","do":"delete","id":3,"token":1}), json!({"action":"download","do":"open","path":"/etc/passwd","token":1})] {
        assert_eq!(web_go(refused.clone()), None, "{refused}");
    }
}

#[test]
fn an_upload_names_one_input_and_absolute_files() {
    let upload = |extra: serde_json::Value| {
        let mut command = json!({"action":"upload","token":1,"files":["/tmp/a.png","/tmp/b.png"]});
        for (key, value) in extra.as_object().unwrap() {
            command[key] = value.clone();
        }
        web_go(command)
    };
    assert_eq!(
        upload(json!({"ref":"e12","selector":null})),
        Some(WebGo::Upload { reference: Some("e12".into()), selector: None, files: vec![WebFile::Path("/tmp/a.png".into()), WebFile::Path("/tmp/b.png".into())] })
    );
    assert_eq!(upload(json!({"selector":"input[type=file]"})).map(|go| matches!(go, WebGo::Upload { selector: Some(_), reference: None, .. })), Some(true));
    assert_eq!(upload(json!({})), None, "no input named");
    assert_eq!(upload(json!({"ref":"e1","selector":"a"})), None, "two inputs named");
    assert_eq!(upload(json!({"ref":""})), None);
    assert_eq!(upload(json!({"ref":"e1","files":[]})), None, "no files");
    assert_eq!(
        upload(json!({"ref":"e1","files":["relative/a.png", {"name":"n.txt","data":"aGVsbG8="}]})),
        Some(WebGo::Upload { reference: Some("e1".into()), selector: None, files: vec![WebFile::Path("relative/a.png".into()), WebFile::Inline { name: "n.txt".into(), data: "aGVsbG8=".into() }] }),
        "a relative path is the web folder's, and a file may be inline"
    );
    assert_eq!(upload(json!({"ref":"e1","files":[{"name":"../n.txt","data":"aGVsbG8="}]})), None, "an inline name is a name, not a path");
    assert_eq!(upload(json!({"ref":"e1","files":[{"name":"n.txt"}]})), None, "an inline file without data");
    // The tree itself is at most 2 MB, so this is the parser's own bound, which a page can't reach through a tree.
    let big = "A".repeat(7 * 1024 * 1024);
    assert_eq!(web_upload(&json!({"ref":"e1","files":[{"name":"a","data":big},{"name":"b","data":big}]})), None, "more than 10 MB of inline files together");
    assert_eq!(upload(json!({"ref":"e1","files":[""]})), None, "an empty path");
    assert_eq!(upload(json!({"ref":"e1","files":["/tmp/a.png", 3]})), None, "a file that isn't a path");
    assert_eq!(upload(json!({"ref":"e1","files":(0..21).map(|n| format!("/tmp/{n}")).collect::<Vec<_>>()})), None, "too many");
    assert_eq!(upload(json!({"ref":"e1","files":["/tmp/a\u{0}b"]})), None);
    assert_eq!(web_go(json!({"action":"upload","ref":"e1","token":1})), None, "files missing");
}

#[test]
fn a_screenshot_diff_needs_an_absolute_baseline_and_a_sane_threshold_and_clip() {
    let base = || json!({"action":"screenshotDiff","token":1,"baseline":"/tmp/base.png"});
    let with = |extra: serde_json::Value| {
        let mut command = base();
        for (key, value) in extra.as_object().unwrap() {
            command[key] = value.clone();
        }
        web_go(command)
    };
    assert_eq!(with(json!({})), Some(WebGo::ScreenshotDiff { baseline: "/tmp/base.png".into(), threshold: 0.1, clip: None, current: None, diff: None }));
    assert_eq!(
        with(json!({"threshold":0.25,"clip":{"x":1,"y":2,"width":30,"height":40},"current":"/tmp/c.png","diff":null})),
        Some(WebGo::ScreenshotDiff { baseline: "/tmp/base.png".into(), threshold: 0.25, clip: Some([1.0, 2.0, 30.0, 40.0]), current: Some("/tmp/c.png".into()), diff: None })
    );
    assert_eq!(web_go(json!({"action":"screenshotDiff","token":1})), None, "no baseline");
    assert_eq!(web_go(json!({"action":"screenshotDiff","token":1,"baseline":""})), None, "an empty baseline");
    assert_eq!(with(json!({"baseline":"base.png"})).map(|go| matches!(go, WebGo::ScreenshotDiff { baseline, .. } if baseline == "base.png")), Some(true), "a relative baseline is the web folder's");
    assert_eq!(with(json!({"threshold":1.5})), None);
    assert_eq!(with(json!({"threshold":-0.1})), None);
    assert_eq!(with(json!({"clip":{"x":0,"y":0,"width":0,"height":10}})), None, "an empty clip");
    assert_eq!(with(json!({"clip":{"x":0,"y":0,"width":10}})), None, "a clip without a height");
    assert_eq!(with(json!({"current":"rel.png"})).map(|go| matches!(go, WebGo::ScreenshotDiff { current: Some(path), .. } if path == "rel.png")), Some(true));
    assert_eq!(with(json!({"diff":7})), None);
}

#[test]
fn a_record_command_is_one_of_four_and_a_start_has_an_mp4_path_and_a_sane_rate() {
    let start = |extra: serde_json::Value| {
        let mut command = json!({"action":"record","do":"start","path":"/tmp/out.mp4","token":1});
        for (key, value) in extra.as_object().unwrap() {
            command[key] = value.clone();
        }
        web_go(command)
    };
    assert_eq!(start(json!({})), Some(WebGo::Record(WebRecord::Start { path: "/tmp/out.mp4".into(), fps: 30, max_ms: 900_000 })));
    assert_eq!(start(json!({"fps":60,"maxMs":5000})), Some(WebGo::Record(WebRecord::Start { path: "/tmp/out.mp4".into(), fps: 60, max_ms: 5000 })));
    assert_eq!(start(json!({"fps":0})), None);
    assert_eq!(start(json!({"fps":61})), None);
    assert_eq!(start(json!({"fps":"fast"})), None);
    assert_eq!(start(json!({"maxMs":0})), None);
    assert_eq!(start(json!({"maxMs":10_000_000})), None);
    assert_eq!(start(json!({"path":"/tmp/out.mov"})), None, "not an mp4");
    assert_eq!(start(json!({"path":"out.mp4"})), Some(WebGo::Record(WebRecord::Start { path: "out.mp4".into(), fps: 30, max_ms: 900_000 })), "a relative path is the web folder's");
    assert_eq!(web_go(json!({"action":"record","do":"start","token":1})), None, "no path");
    for (name, record) in [("status", WebRecord::Status), ("stop", WebRecord::Stop), ("cancel", WebRecord::Cancel)] {
        assert_eq!(web_go(json!({"action":"record","do":name,"token":1})), Some(WebGo::Record(record)));
    }
    assert_eq!(web_go(json!({"action":"record","do":"pause","token":1})), None);
    assert_eq!(web_go(json!({"action":"record","token":1})), None);
}

#[test]
fn an_input_command_is_a_short_list_of_mouse_key_and_text_events_in_bounds() {
    let input = |events: serde_json::Value| web_go(json!({"action":"input","events":events,"token":1}));
    let click = json!([
        {"t":"mouse","type":"mouseMoved","x":10.5,"y":20},
        {"t":"mouse","type":"mousePressed","x":10.5,"y":20,"button":"left","buttons":1,"clickCount":1},
        {"t":"mouse","type":"mouseReleased","x":10.5,"y":20,"button":"left","clickCount":1}
    ]);
    assert_eq!(
        input(click.clone()),
        Some(WebGo::Input(vec![
            WebInput::Mouse { kind: "mouseMoved", x: 10.5, y: 20.0, button: "none", buttons: 0, click_count: 0, modifiers: 0 },
            WebInput::Mouse { kind: "mousePressed", x: 10.5, y: 20.0, button: "left", buttons: 1, click_count: 1, modifiers: 0 },
            WebInput::Mouse { kind: "mouseReleased", x: 10.5, y: 20.0, button: "left", buttons: 0, click_count: 1, modifiers: 0 },
        ]))
    );
    // Insert and Delete alone, or Delete with Ctrl, touch no clipboard.
    for plain in [json!({"t":"key","type":"rawKeyDown","key":"Insert","vk":45}), json!({"t":"key","type":"rawKeyDown","key":"Delete","vk":46,"modifiers":2})] {
        assert!(input(json!([plain])).is_some(), "{plain}");
    }
    assert_eq!(
        input(json!([{"t":"key","type":"rawKeyDown","key":"a","code":"KeyA","vk":65,"modifiers":2,"commands":["selectAll"]},{"t":"text","text":"hi\n"}])),
        Some(WebGo::Input(vec![
            WebInput::Key { kind: "rawKeyDown", key: "a".into(), code: "KeyA".into(), vk: 65, text: None, modifiers: 2, commands: vec!["selectAll"] },
            WebInput::Text("hi\n".into()),
        ]))
    );
    for refused in [
        json!([]),
        json!([{"t":"mouse","type":"mouseWheel","x":1,"y":1}]),
        json!([{"t":"mouse","type":"mouseMoved","x":1e9,"y":1}]),
        json!([{"t":"mouse","type":"mouseMoved","x":1,"y":1,"button":"right"}]),
        json!([{"t":"mouse","type":"mouseMoved","x":1,"y":1,"clickCount":99}]),
        json!([{"t":"key","type":"keyDown","key":"a","commands":["format"]}]),
        // The person's clipboard is no agent's to read or write.
        json!([{"t":"key","type":"rawKeyDown","key":"v","modifiers":4,"commands":["paste"]}]),
        json!([{"t":"key","type":"rawKeyDown","key":"c","modifiers":4,"commands":["copy"]}]),
        json!([{"t":"key","type":"rawKeyDown","key":"x","modifiers":4,"commands":["cut"]}]),
        json!([{"t":"key","type":"rawKeyDown","key":"Insert","code":"Insert","vk":45,"modifiers":8}]),
        json!([{"t":"key","type":"rawKeyDown","key":"Insert","vk":45,"modifiers":2}]),
        json!([{"t":"key","type":"rawKeyDown","key":"x","code":"Insert","modifiers":8}]),
        json!([{"t":"key","type":"rawKeyDown","key":"Delete","code":"Delete","vk":46,"modifiers":8}]),
        json!([{"t":"key","type":"keyDown","key":"a","modifiers":16}]),
        json!([{"t":"key","type":"keyDown","key":"a".repeat(33)}]),
        json!([{"t":"text","text":""}]),
        json!([{"t":"text","text":"a".repeat(100_001)}]),
        json!([{"t":"script","text":"1"}]),
        json!(vec![json!({"t":"text","text":"a"}); 257]),
        json!("click"),
    ] {
        assert_eq!(input(refused.clone()), None, "{refused}");
    }
    assert_eq!(web_go(json!({"action":"input","token":1})), None, "no events");
}

#[test]
fn a_network_command_filters_in_bounds_and_a_body_needs_a_request() {
    let network = |extra: serde_json::Value| {
        let mut command = json!({"action":"network","token":1});
        for (key, value) in extra.as_object().unwrap() {
            command[key] = value.clone();
        }
        web_go(command)
    };
    assert_eq!(network(json!({})), Some(WebGo::Network(WebNetwork { limit: 100, ..Default::default() })));
    assert_eq!(
        network(json!({"url":"/api/","status":"4xx","type":"XHR","since":1700000000000.0,"limit":20})),
        Some(WebGo::Network(WebNetwork { url: Some("/api/".into()), status: Some("4xx".into()), kind: Some("XHR".into()), since: Some(1.7e12), limit: 20, detail: None, body: false }))
    );
    assert_eq!(
        network(json!({"detail":"1000.5","body":true})),
        Some(WebGo::Network(WebNetwork { limit: 100, detail: Some("1000.5".into()), body: true, ..Default::default() }))
    );
    for refused in [json!({"body":true}), json!({"limit":0}), json!({"limit":501}), json!({"since":-1}), json!({"status":"4xxxxxxxxx"}), json!({"url":""}), json!({"body":"yes","detail":"1"})] {
        assert_eq!(network(refused.clone()), None, "{refused}");
    }
}

#[test]
fn a_snapshot_is_of_what_shows_the_whole_page_or_a_clip_in_bounds() {
    let shot = |extra: serde_json::Value| {
        let mut command = json!({"action":"snapshot","token":1});
        for (key, value) in extra.as_object().unwrap() {
            command[key] = value.clone();
        }
        web_go(command)
    };
    assert_eq!(shot(json!({})), Some(WebGo::Snapshot(WebShot::default())));
    assert_eq!(shot(json!({"fullPage":false,"clip":null,"path":null})), Some(WebGo::Snapshot(WebShot::default())));
    assert_eq!(shot(json!({"fullPage":true,"path":"/tmp/x/a.png"})), Some(WebGo::Snapshot(WebShot { full_page: true, clip: None, path: Some("/tmp/x/a.png".into()) })));
    assert_eq!(shot(json!({"clip":[-10.5,2000,300,9000]})), Some(WebGo::Snapshot(WebShot { clip: Some([-10.5, 2000.0, 300.0, 9000.0]), ..Default::default() })), "outside the viewport");
    for refused in [
        json!({"fullPage":true,"clip":[0,0,10,10]}),
        json!({"fullPage":"yes"}),
        json!({"clip":[0,0,0,10]}),
        json!({"clip":[0,0,10,-1]}),
        json!({"clip":[0,0,10]}),
        json!({"clip":[0,0,10,10,10]}),
        json!({"clip":{"x":0,"y":0,"width":10,"height":10}}),
        json!({"clip":[0,"0",10,10]}),
        json!({"clip":[0,0,10,1e9]}),
        json!({"clip":[-1e9,0,10,10]}),
        json!({"path":""}),
        json!({"path":7}),
        json!({"path":"/tmp/a\u{0}b"}),
    ] {
        assert_eq!(shot(refused.clone()), None, "{refused}");
    }
}

#[test]
fn an_emulation_is_a_small_object_and_styles_name_a_ref_and_a_few_properties() {
    let set = json!({"viewport":{"width":390,"height":844},"cpu":null,"nonsense":1});
    assert_eq!(web_go(json!({"action":"emulate","set":set,"token":1})), Some(WebGo::Emulate(set.as_object().unwrap().clone())), "what it holds is read where it is used");
    for refused in [json!({"action":"emulate","token":1}), json!({"action":"emulate","set":"dark","token":1}), json!({"action":"emulate","set":{"userAgent":"a".repeat(5000)},"token":1})] {
        assert_eq!(web_go(refused.clone()), None, "{refused}");
    }

    let styles = |extra: serde_json::Value| {
        let mut command = json!({"action":"styles","ref":"e12","token":1});
        for (key, value) in extra.as_object().unwrap() {
            command[key] = value.clone();
        }
        web_go(command)
    };
    assert_eq!(styles(json!({})), Some(WebGo::Styles { reference: "e12".into(), properties: vec![] }));
    assert_eq!(styles(json!({"properties":["color","--gap_2"]})), Some(WebGo::Styles { reference: "e12".into(), properties: vec!["color".into(), "--gap_2".into()] }));
    for refused in [
        json!({"ref":null}),
        json!({"ref":""}),
        json!({"ref":"e".repeat(65)}),
        json!({"properties":"color"}),
        json!({"properties":["color", 3]}),
        json!({"properties":[""]}),
        json!({"properties":["color: red"]}),
        json!({"properties":["a".repeat(65)]}),
        json!({"properties":vec!["color"; 41]}),
    ] {
        assert_eq!(styles(refused.clone()), None, "{refused}");
    }
}

#[test]
fn a_reload_may_skip_the_cache() {
    assert_eq!(web_go(json!({"action":"reload","token":1})), Some(WebGo::Reload { ignore_cache: false }));
    assert_eq!(web_go(json!({"action":"reload","url":null,"ignoreCache":null,"token":1})), Some(WebGo::Reload { ignore_cache: false }));
    assert_eq!(web_go(json!({"action":"reload","ignoreCache":true,"token":1})), Some(WebGo::Reload { ignore_cache: true }));
    assert_eq!(web_go(json!({"action":"reload","ignoreCache":"yes","token":1})), None);
}

#[test]
fn a_pdf_has_a_pictures_path_a_sane_scale_and_plain_page_ranges() {
    let pdf = |extra: serde_json::Value| {
        let mut command = json!({"action":"pdf","token":1});
        for (key, value) in extra.as_object().unwrap() {
            command[key] = value.clone();
        }
        web_go(command)
    };
    let plain = WebPdf { path: None, landscape: false, background: false, scale: 1.0, page_ranges: None };
    assert_eq!(pdf(json!({})), Some(WebGo::Pdf(plain.clone())));
    assert_eq!(pdf(json!({"path":null,"landscape":null,"background":null,"scale":null,"pageRanges":""})), Some(WebGo::Pdf(plain.clone())), "no ranges is every page");
    assert_eq!(
        pdf(json!({"path":"/tmp/x/a.pdf","landscape":true,"background":true,"scale":0.1,"pageRanges":"1-5, 8,11-13"})),
        Some(WebGo::Pdf(WebPdf { path: Some("/tmp/x/a.pdf".into()), landscape: true, background: true, scale: 0.1, page_ranges: Some("1-5, 8,11-13".into()) }))
    );
    assert_eq!(pdf(json!({"path":"out.pdf","scale":2})), Some(WebGo::Pdf(WebPdf { path: Some("out.pdf".into()), scale: 2.0, ..plain })), "a relative path is the web folder's");
    for refused in [
        json!({"scale":0.09}),
        json!({"scale":2.01}),
        json!({"scale":"1"}),
        json!({"landscape":"yes"}),
        json!({"background":1}),
        json!({"pageRanges":"1-2; 3"}),
        json!({"pageRanges":"first"}),
        json!({"pageRanges":"1,".repeat(51)}),
        json!({"pageRanges":3}),
        json!({"path":""}),
        json!({"path":7}),
        json!({"path":"/tmp/a\u{0}b.pdf"}),
    ] {
        assert_eq!(pdf(refused.clone()), None, "{refused}");
    }
}

#[test]
fn mocks_are_a_short_list_of_objects_or_none_to_only_ask_which_are_in_force() {
    let mocks = json!([{"url":"https://api.test/*","status":404,"body":"{}"},{"url":"*.png","fail":true,"anything":"read where it is used"}]);
    let listed: Vec<Map<String, Value>> = mocks.as_array().unwrap().iter().map(|mock| mock.as_object().unwrap().clone()).collect();
    assert_eq!(web_go(json!({"action":"mock","mocks":mocks,"token":1})), Some(WebGo::Mock(Some(listed))));
    assert_eq!(web_go(json!({"action":"mock","mocks":[],"token":1})), Some(WebGo::Mock(Some(vec![]))), "none in force");
    assert_eq!(web_go(json!({"action":"mock","mocks":null,"token":1})), Some(WebGo::Mock(None)));
    assert_eq!(web_go(json!({"action":"mock","token":1})), Some(WebGo::Mock(None)));
    for refused in [json!("*"), json!([1]), json!([{"url":"*"}, "*"]), json!(vec![json!({"url":"*"}); WEB_MOCKS_MAX + 1]), json!({"url":"*"})] {
        assert_eq!(web_go(json!({"action":"mock","mocks":refused,"token":1})), None, "{refused}");
    }
}

#[test]
fn logpoints_are_a_short_list_of_objects_or_none_to_only_ask_which_are_in_force() {
    let points = json!([{"url":"app.js","line":3,"expression":"x"},{"url":"b.js","line":1,"column":null,"expression":"y","anything":"read where it is used"}]);
    let listed: Vec<Map<String, Value>> = points.as_array().unwrap().iter().map(|point| point.as_object().unwrap().clone()).collect();
    assert_eq!(web_go(json!({"action":"logpoints","points":points,"token":1})), Some(WebGo::Logpoints(Some(listed))));
    assert_eq!(web_go(json!({"action":"logpoints","points":[],"token":1})), Some(WebGo::Logpoints(Some(vec![]))), "none in force");
    assert_eq!(web_go(json!({"action":"logpoints","points":null,"token":1})), Some(WebGo::Logpoints(None)));
    assert_eq!(web_go(json!({"action":"logpoints","token":1})), Some(WebGo::Logpoints(None)));
    for refused in [json!("app.js"), json!([1]), json!(vec![json!({"url":"a"}); WEB_LOGPOINTS_MAX + 1]), json!({"url":"a"})] {
        assert_eq!(web_go(json!({"action":"logpoints","points":refused,"token":1})), None, "{refused}");
    }
}

#[test]
fn a_memory_command_takes_one_compares_two_or_asks_what_keeps_a_class_alive() {
    // What a plugin leaves out is null.
    let memory = |what: &str, given: serde_json::Value| {
        let mut command = json!({"action":"memory","do":what,"path":null,"before":null,"after":null,"name":null,"limit":null,"token":1});
        for (key, value) in given.as_object().unwrap() {
            command[key] = value.clone();
        }
        web_go(command)
    };
    assert_eq!(memory("take", json!({})), Some(WebGo::Memory(WebMemory::Take { path: None })));
    assert_eq!(web_go(json!({"action":"memory","do":"take","token":1})), Some(WebGo::Memory(WebMemory::Take { path: None })));
    assert_eq!(memory("take", json!({"path":"/tmp/x/a.heapsnapshot"})), Some(WebGo::Memory(WebMemory::Take { path: Some("/tmp/x/a.heapsnapshot".into()) })));
    assert_eq!(memory("compare", json!({"before":"a.heapsnapshot","after":"/tmp/x/b"})), Some(WebGo::Memory(WebMemory::Compare { before: "a.heapsnapshot".into(), after: "/tmp/x/b".into() })));
    assert_eq!(memory("retainers", json!({"path":"/tmp/x/a","name":"Row"})), Some(WebGo::Memory(WebMemory::Retainers { path: "/tmp/x/a".into(), name: "Row".into(), limit: 3 })));
    assert_eq!(memory("retainers", json!({"path":"/tmp/x/a","name":"Row","limit":5})), Some(WebGo::Memory(WebMemory::Retainers { path: "/tmp/x/a".into(), name: "Row".into(), limit: 5 })));
    for (what, refused) in [
        ("take", json!({"path":""})),
        ("take", json!({"path":7})),
        ("compare", json!({"before":"a"})),
        ("compare", json!({"before":"a","after":"/tmp/a\u{0}b"})),
        ("retainers", json!({"path":"a"})),
        ("retainers", json!({"name":"Row"})),
        ("retainers", json!({"path":"a","name":""})),
        ("retainers", json!({"path":"a","name":"a".repeat(201)})),
        ("retainers", json!({"path":"a","name":"Row","limit":0})),
        ("retainers", json!({"path":"a","name":"Row","limit":6})),
        ("retainers", json!({"path":"a","name":"Row","limit":"3"})),
        ("dump", json!({})),
    ] {
        assert_eq!(memory(what, refused.clone()), None, "{what} {refused}");
    }
    assert_eq!(web_go(json!({"action":"memory","token":1})), None);
}

#[test]
fn a_certificate_choice_find_zoom_and_inspect_are_commands_in_bounds() {
    assert_eq!(web_go(json!({"action":"certificate","proceed":true,"token":1})), Some(WebGo::Certificate { proceed: true }));
    assert_eq!(web_go(json!({"action":"certificate","proceed":false,"token":1})), Some(WebGo::Certificate { proceed: false }));
    assert_eq!(web_go(json!({"action":"certificate","token":1})), None, "the choice is said, never assumed");
    assert_eq!(web_go(json!({"action":"certificate","proceed":"yes","token":1})), None);

    let find = |extra: serde_json::Value| {
        let mut command = json!({"action":"find","token":1});
        for (key, value) in extra.as_object().unwrap() {
            command[key] = value.clone();
        }
        web_go(command)
    };
    assert_eq!(find(json!({"text":"cat"})), Some(WebGo::Find { text: "cat".into(), forward: true, again: false }));
    assert_eq!(find(json!({"text":"cat","forward":false,"again":true})), Some(WebGo::Find { text: "cat".into(), forward: false, again: true }));
    assert_eq!(find(json!({})), None, "no text");
    assert_eq!(find(json!({"text":""})), None, "an empty search is stopFind's");
    assert_eq!(find(json!({"text":"a\nb"})), None);
    assert_eq!(find(json!({"text":"a".repeat(501)})), None);
    assert_eq!(web_go(json!({"action":"stopFind","token":1})), Some(WebGo::StopFind));

    for (name, zoom) in [("in", WebZoom::In), ("out", WebZoom::Out), ("reset", WebZoom::Reset)] {
        assert_eq!(web_go(json!({"action":"zoom","do":name,"token":1})), Some(WebGo::Zoom(zoom)));
    }
    assert_eq!(web_go(json!({"action":"zoom","do":"huge","token":1})), None);
    assert_eq!(web_go(json!({"action":"zoom","token":1})), None);
    assert_eq!((WebZoom::In.step(), WebZoom::Out.step(), WebZoom::Reset.step()), (1, -1, 0));
    assert_eq!(web_go(json!({"action":"inspect","token":1})), Some(WebGo::Inspect));
}

#[test]
fn a_page_names_the_keys_it_takes_even_ones_wings_binds_but_never_the_windows_or_the_editing_keys() {
    let parsed = tree(json!([{"id":1,"type":"Page","props":{
        "onShortcut":"1:onShortcut",
        "shortcuts":["cmd-t","cmd-w","cmd-shift-t","cmd-[","cmd-]","cmd-f","cmd-g","cmd-shift-g","cmd-alt-i","cmd-l","cmd-r",
            "cmd-q","cmd-c","cmd-v","cmd-1","cmd-k","t","shift-t","nonsense",7]
    },"children":[]}])).unwrap();
    let Node::Page(page) = &parsed.children[0] else { panic!("a page") };
    assert_eq!(page.on_shortcut.as_deref(), Some("1:onShortcut"));
    let names: Vec<_> = page.claims.iter().map(|claim| claim.name.as_str()).collect();
    assert_eq!(names, ["cmd-t", "cmd-w", "cmd-shift-t", "cmd-[", "cmd-]", "cmd-f", "cmd-g", "cmd-shift-g", "cmd-alt-i", "cmd-l", "cmd-r"]);
    let shift_t = page.claims.iter().find(|claim| claim.name == "cmd-shift-t").unwrap();
    assert_eq!((shift_t.key.cmd, shift_t.key.shift, shift_t.key.key.as_str()), (true, true, "t"));
    // A button's own shortcut still can't take what Wings binds.
    assert_eq!(Shortcut::parse("cmd-t"), None);
    assert!(Shortcut::parse_claim("cmd-t").is_some());
    let none = tree(json!([{"id":1,"type":"Page","props":{},"children":[]}])).unwrap();
    let Node::Page(page) = &none.children[0] else { panic!("a page") };
    assert!(page.claims.is_empty() && page.on_shortcut.is_none());
}

/// The keys a page names in `keepsPageKeys` leave the keyboard in its web page; a name it doesn't also take does nothing.
#[test]
fn a_page_says_which_of_its_keys_leave_the_keyboard_in_its_web_page() {
    let parsed = tree(json!([{"id":1,"type":"Page","props":{
        "onShortcut":"1:onShortcut", "shortcuts":["cmd-l","cmd-r","cmd-="], "keepsPageKeys":["cmd-r","cmd-=","cmd-shift-p",3]
    },"children":[]}])).unwrap();
    let Node::Page(page) = &parsed.children[0] else { panic!("a page") };
    let keeps: Vec<_> = page.claims.iter().map(|claim| (claim.name.as_str(), claim.keeps_page)).collect();
    assert_eq!(keeps, [("cmd-l", false), ("cmd-r", true), ("cmd-=", true)]);
}

/// A text that shows only while its stack is pointed at (a chat's reply and its time).
#[test]
fn a_stack_can_show_texts_of_its_own_on_hover() {
    let parsed = tree(json!([
        {"id":1,"type":"Stack","props":{"hoverGroup":true},"children":[{"id":2,"type":"Text","props":{"showOnHover":true},"children":[]}]},
        {"id":3,"type":"Stack","props":{"hoverGroup":"yes"},"children":[{"id":4,"type":"Text","props":{},"children":[]}]}
    ]));
    let shown: Vec<(bool, bool)> = parsed.unwrap().children.iter().map(|node| match node {
        Node::Stack(stack) => (stack.hover_group, matches!(&stack.children[0], Node::Text(text) if text.show_on_hover)),
        other => panic!("{other:?}"),
    }).collect();
    assert_eq!(shown, [(true, true), (false, false)]);
}

/// A `Diagram` of Mermaid keeps its source as a code node the page's walks see; a kind this Wings can't draw is dropped.
#[test]
fn a_mermaid_diagram_parses_with_its_source_as_code_and_another_kind_is_dropped() {
    let parsed = tree(json!([
        {"id":1,"type":"Diagram","props":{"kind":"mermaid","source":"flowchart LR\n A-->B"}},
        {"id":2,"type":"Diagram","props":{"kind":"plantuml","source":"x"}},
    ]))
    .unwrap();
    assert_eq!(parsed.children.len(), 1);
    let Node::Diagram(diagram) = &parsed.children[0] else { panic!("a diagram") };
    assert_eq!(diagram.source, "flowchart LR\n A-->B");
    assert_eq!(plain_text(&parsed.children), "flowchart LR\n A-->B");
    assert!(matches!(&parsed.children[0].parts()[..], [[Node::Code(_)]]));
}

/// A `WebView`'s `partition` is a folder name: a short run of `a-z`, `0-9` and `-`, and any other is none.
#[test]
fn a_web_views_partition_is_a_short_name_of_lowercase_letters_digits_and_dashes() {
    let parsed = tree(json!([
        {"id":1,"type":"WebView","props":{"name":"a","partition":"work-2"}},
        {"id":2,"type":"WebView","props":{"name":"b","partition":"../escape"}},
        {"id":3,"type":"WebView","props":{"name":"c","partition":"Work"}},
        {"id":4,"type":"WebView","props":{"name":"d","partition":"x".repeat(33)}},
        {"id":5,"type":"WebView","props":{"name":"e","partition":""}},
        {"id":6,"type":"WebView","props":{"name":"f"}}
    ]))
    .unwrap();
    let partitions: Vec<String> = parsed
        .children
        .iter()
        .map(|node| match node {
            Node::WebView(web) => web.partition.clone(),
            other => panic!("not a web view: {other:?}"),
        })
        .collect();
    assert_eq!(partitions, ["work-2", "", "", "", "", ""]);
}

/// A partition asked for and refused loads nothing, so it never falls back to the plugin's one store and its sign-ins.
#[test]
fn a_web_view_with_a_refused_partition_loads_nothing() {
    let parsed = tree(json!([
        {"id":1,"type":"WebView","props":{"name":"a","url":"https://claude.ai/","partition":"Work","command":{"action":"load","url":"https://claude.ai/","token":1}}},
        {"id":2,"type":"WebView","props":{"name":"b","url":"https://claude.ai/","partition":"work"}},
        {"id":3,"type":"WebView","props":{"name":"c","url":"https://claude.ai/","command":{"action":"load","url":"https://claude.ai/","token":1}}}
    ]))
    .unwrap();
    let loads: Vec<(bool, usize)> = parsed
        .children
        .iter()
        .map(|node| match node {
            Node::WebView(web) => (web.url.is_some(), web.commands.len()),
            other => panic!("not a web view: {other:?}"),
        })
        .collect();
    assert_eq!(loads, [(false, 0), (true, 0), (true, 1)]);
}

/// A split button's halves say which side they keep rounded; anything else is a whole button.
#[test]
fn a_buttons_join_names_its_half_of_a_split_button() {
    let parsed = tree(json!([
        {"id":1,"type":"Button","props":{"join":"start","label":"Allow"}},
        {"id":2,"type":"Button","props":{"join":"end","label":"More"}},
        {"id":3,"type":"Button","props":{"join":"middle","label":"Deny"}}
    ]))
    .unwrap();
    let joins: Vec<Option<Join>> = parsed
        .children
        .iter()
        .map(|node| match node {
            Node::Button(button) => button.join,
            other => panic!("not a button: {other:?}"),
        })
        .collect();
    assert_eq!(joins, [Some(Join::Start), Some(Join::End), None]);
}

/// The removed and added bands of one change, even in two columns, have the words that changed marked past their gutters;
/// a band with no partner, or a `pair` naming two removed bands, has none.
#[test]
fn the_two_bands_of_a_change_have_their_changed_words_marked() {
    let band = |id: u64, tone: &str, code: &str, pair: &str| json!({"id":id,"type":"Code","props":{"code":code,"tone":tone,"pair":pair,"gutter":6}});
    let column = |child: Value| json!({"id":0,"type":"Stack","props":{},"children":[child]});
    let parsed = tree(json!([
        {"id":1,"type":"Row","props":{},"children":[
            column(band(2, "danger", "1   − let a = first(x);\n2   − same line", "c1")),
            column(band(3, "success", "  1 + let a = second(x);\n", "c1")),
        ]},
        band(4, "danger", "3   − let b = first(y);", "alone"),
        band(5, "danger", "4   − let c = 1;", "two"),
        band(6, "danger", "5   − let c = 2;", "two"),
    ]))
    .unwrap();
    let mut codes = Vec::new();
    fn find<'a>(nodes: &'a [Node], into: &mut Vec<&'a Code>) {
        for node in nodes {
            match node {
                Node::Code(code) => into.push(code),
                node => node.parts().into_iter().for_each(|part| find(part, into)),
            }
        }
    }
    find(&parsed.children, &mut codes);
    let words = |code: &Code| -> Vec<Vec<String>> {
        code.text.split('\n').zip(code.changed.iter().chain(std::iter::repeat(&Vec::new()))).map(|(line, words)| words.iter().map(|word| line[word.clone()].to_owned()).collect()).collect()
    };
    assert_eq!(words(codes[0]), [vec!["first".to_owned()], vec![]]);
    assert_eq!(words(codes[1]), [vec!["second".to_owned()], vec![]], "the empty line under it pads the column");
    for unpaired in &codes[2..] {
        assert!(unpaired.changed.iter().all(Vec::is_empty), "{:?}", unpaired.text);
    }
}
