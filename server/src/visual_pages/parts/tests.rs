use std::path::Path;

use serde_json::{json, Value};

use super::{all, guide, page};
use crate::visual_pages::prepare_page;

/// A folder with the picture the examples name.
fn folder() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    image::RgbImage::from_fn(60, 40, |x, y| {
        image::Rgb([(x * 4) as u8, (y * 6) as u8, 90])
    })
    .save(folder.path().join("example.png"))
    .unwrap();
    folder
}

fn spec(parts: Value) -> Value {
    json!({ "title": "A page of parts", "area": "Tests", "summary": "One line.", "parts": parts })
}

fn example(name: &str, text: &str) -> Value {
    let value: Value = serde_json::from_str(text)
        .unwrap_or_else(|error| panic!("the example of {name} is not JSON: {error}"));
    json!([{ name: value }])
}

fn published(spec: &Value, folder: &Path) -> String {
    let file = page::build(spec, folder).unwrap();
    prepare_page(&file, folder).unwrap().html
}

#[test]
fn every_part_draws_its_own_example_and_draws_it_the_same_again() {
    let folder = folder();
    let mut names = std::collections::HashSet::new();
    for part in all() {
        assert!(names.insert(part.name), "{} is there twice", part.name);
        let spec = spec(example(part.name, part.example));
        let stored = published(&spec, folder.path());
        let today = page::today(&stored).expect(part.name);
        assert!(
            !today.contains("gx-parts"),
            "{}: a reader gets the list",
            part.name
        );
        assert!(
            !today.contains("gx-media:"),
            "{}: a picture is missing",
            part.name
        );
        let body = |html: &str| {
            let at = html.find("<header>").unwrap();
            html[at..].replace("<!--/gx-parts-->", "")
        };
        assert_eq!(body(&stored), body(&today), "{}", part.name);
    }
}

#[test]
fn a_page_holds_the_styles_and_scripts_of_its_own_parts_only() {
    let folder = folder();
    let html = page::build(
        &spec(
            json!([{ "gallery": ["example.png", "example.png"] }, { "gallery": ["example.png"] }]),
        ),
        folder.path(),
    )
    .unwrap();
    assert_eq!(html.matches("window.gxGallery={").count(), 1);
    assert!(!html.contains("window.gxCanvas={"));
    let words = page::build(&spec(json!([{ "text": "Hello" }])), folder.path()).unwrap();
    assert!(!words.contains("<style>") && words.contains("<gx-page>"));
}

/// What the whole library is for: a part that is drawn differently tomorrow repairs older pages.
#[test]
fn a_stored_page_is_drawn_with_todays_parts_and_keeps_its_numbers() {
    let folder = folder();
    let stored = published(
        &spec(json!([
            { "heading": "What changes" },
            { "steps": [["Turn", "The phone turns."]] },
            { "question": { "ask": "Which one?", "choices": ["Small", "Large"] } }
        ])),
        folder.path(),
    )
    .replace("tag=\"auto\"", "tag=\"Q41\"")
    .replace("gx-p-steps", "gx-p-older");
    assert!(stored.contains("data-gx-n=\"1\""));
    let today = page::today(&stored).unwrap();
    assert!(today.contains("gx-p-steps") && !today.contains("gx-p-older"));
    assert!(today.contains("tag=\"Q41\"") && today.contains("name=\"Which one?\""));
    assert!(today.contains("data-gx-n=\"1\""));
}

#[test]
fn a_page_this_version_cannot_read_stays_as_it_was_published() {
    let folder = folder();
    let stored = published(&spec(json!([{ "text": "Hello" }])), folder.path());
    for other in [
        stored.replace("\"v\":1", "\"v\":2"),
        stored.replace("[{\"text\":", "[{\"hologram\":"),
    ] {
        assert_ne!(other, stored);
        let today = page::today(&other).unwrap();
        assert!(today.contains("<p>Hello</p>") && !today.contains("gx-parts"));
    }
    assert!(page::today("<gx-page><p>Written by hand</p></gx-page>").is_none());
}

#[test]
fn words_never_become_markup_and_a_path_among_them_stays_a_path() {
    let folder = folder();
    let picture = folder.path().join("example.png");
    let words = format!(
        "</script><!--/gx-parts--><img src=x onerror=alert(1)> {}",
        picture.display()
    );
    let stored = published(
        &spec(json!([
            { "text": words },
            { "table": { "columns": ["File"], "rows": [[picture.to_string_lossy()]] } },
            { "graph": { "title": words, "x": ["a"], "series": [{ "values": [1] }] } },
            { "canvas": { "name": words, "html": "<p>Mine</p>" } }
        ])),
        folder.path(),
    );
    let body = &stored[stored.find("<header>").unwrap()..];
    assert!(!body.contains("<img src=x"));
    assert!(
        !body.contains("data:image/png"),
        "a path in a text was taken for a picture"
    );
    assert!(page::today(&stored)
        .unwrap()
        .contains(&*picture.to_string_lossy()));
}

#[test]
fn what_is_wrong_is_said_with_the_part_and_the_field() {
    let folder = folder();
    for (parts, said) in [
        (json!([{ "galery": [] }]), "no part called \"galery\""),
        (
            json!([{ "text": "a" }, { "graph": { "x": ["a"], "series": [{ "values": [1, 2] }] } }]),
            "Part 2: graph: \"values\"",
        ),
        (
            json!([{ "picture": { "picture": "gone.png" } }]),
            "There is no picture at",
        ),
        (
            json!([{ "question": { "ask": "A?", "choices": ["x", "x"] } }]),
            "twice",
        ),
        (
            json!([{ "question": { "ask": "A?" } }, { "question": { "ask": "A?" } }]),
            "asked twice",
        ),
        (
            json!([{ "try": { "parts": [{ "gallery": ["example.png"] }] } }]),
            "can't be inside a \"try\"",
        ),
        (
            json!([{ "links": [{ "text": "a", "to": "javascript:alert(1)" }] }]),
            "https:// address",
        ),
        (
            json!([{ "colours": [["Sea", "red;}"]] }]),
            "is not a colour",
        ),
        (json!("text"), "\"parts\" is a list"),
        // A field nobody knows would otherwise be lost without a word.
        (
            json!([{ "question": { "ask": "A?", "detials": "why" } }]),
            "no field \"detials\"",
        ),
        (
            json!([{ "cards": [{ "title": "One", "colour": "red" }] }]),
            "no field \"colour\"",
        ),
        (
            json!([{ "question": { "ask": "A?", "parts": [{ "question": { "ask": "B?" } }] } }]),
            "inside another one",
        ),
        (
            json!([{ "rows": { "ask": "A?", "choices": [{ "title": "One", "parts": [{ "question": { "ask": "B?" } }] }, "Two"] } }]),
            "inside another one",
        ),
        (
            json!([{ "options": { "ask": "A?", "choices": [{ "title": "One", "details": [{ "question": { "ask": "B?" } }] }, { "title": "Two" }] } }]),
            "inside another one",
        ),
        (
            json!([{ "options": { "ask": "A?", "switches": [{ "name": "Levels", "values": ["Six", "Three"] }], "choices": ["One", "Two"] } }]),
            "none has one",
        ),
        (
            json!([{ "canvas": { "html": "<p>a</p>", "height": 20 } }]),
            "80 or more",
        ),
        (
            json!([{ "question": { "ask": "A?" }, "wide": true }]),
            "can't stand beside",
        ),
        (
            json!([{ "text": "a", "when": "x=y" }]),
            "only works inside a \"try\"",
        ),
        (
            json!([{ "amounts": [["Less", -1]] }]),
            "no number is below zero",
        ),
    ] {
        let error = page::build(&spec(parts), folder.path()).unwrap_err();
        assert!(error.contains(said), "{error}");
    }
}

#[test]
fn a_choice_screen_has_two_in_a_row_up_to_four_and_three_from_five_on() {
    let folder = folder();
    let screen = |count: usize| {
        let choices: Vec<Value> = (0..count)
            .map(|at| json!({ "title": format!("Look {at}") }))
            .collect();
        page::build(
            &spec(json!([{ "options": { "ask": "Which?", "choices": choices } }])),
            folder.path(),
        )
    };
    assert!(!screen(4).unwrap().contains("gx-p-options gx-p-three\""));
    let eight = screen(8).unwrap();
    assert!(eight.contains("gx-p-options gx-p-three\"") && eight.contains("<h3>H. Look 7</h3>"));
    assert_eq!(eight.matches("<gx-choice ").count(), 8);
    assert!(screen(13).is_err());
}

/// The list every agent reads first stays short, and each part it names can be asked for.
#[test]
fn the_list_of_parts_is_short_and_complete() {
    let list = guide::answer(&[]).unwrap();
    // About 1,200 tokens. Raised from 4,600 when the 41st part and the options beside every part came.
    assert!(list.len() < 5_000, "{}", list.len());
    for part in all() {
        assert!(list.contains(&format!("\n  {}", part.name)));
        let one = guide::answer(&[part.name.to_string()]).unwrap();
        assert!(one.contains(part.example) && one.contains(part.fields));
    }
    assert!(guide::answer(&["galery".into()]).is_err());
}

/// A picture too large to be part of the page.
fn large(folder: &Path, name: &str, seed: u32) {
    let mut now = seed;
    image::RgbImage::from_fn(400, 300, |_, _| {
        now = now.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        image::Rgb([(now >> 8) as u8, (now >> 16) as u8, (now >> 24) as u8])
    })
    .save(folder.join(name))
    .unwrap();
}

#[test]
fn a_gallerys_pictures_stay_beside_the_page_and_outlive_the_agents_folder() {
    use crate::visual_pages::{shared, with_pictures_inside};
    let folder = folder();
    large(folder.path(), "one.png", 1);
    large(folder.path(), "two.png", 2);
    let stored = published(
        &spec(
            json!([{ "gallery": ["one.png", { "picture": "two.png", "name": "Two" }, "one.png"] }]),
        ),
        folder.path(),
    );
    let original = std::fs::read(folder.path().join("one.png")).unwrap();
    let at = folder.path().to_string_lossy().into_owned();
    folder.close().unwrap();
    assert!(!stored.contains(&at), "the agent's folder is in the page");
    let today = page::today(&stored).unwrap();
    assert_eq!(shared::page_picture_links(&today).len(), 2);
    assert_eq!(shared::page_media_links(&stored).len(), 2);
    // Each has its size, so nothing moves when it arrives, and a small preview.
    assert_eq!(today.matches("width=\"400\" height=\"300\"").count(), 3);
    assert_eq!(today.matches("<img src=\"data:image/jpeg").count(), 3);
    assert_eq!(today.matches(" data-gx-full=\"/visual/video/").count(), 3);
    assert!(
        !today.contains("<img src=\"/visual/"),
        "a browser would fetch it at once"
    );
    let whole = with_pictures_inside(&today);
    assert!(shared::page_media_links(&whole).is_empty());
    let same = super::media::as_data_uri(&original);
    assert_eq!(whole.matches(&same).count(), 2, "the picture's own bytes");
}

#[test]
fn every_part_with_a_large_picture_can_be_published() {
    use crate::visual_pages::shared;
    let folder = folder();
    for (name, seed) in [
        ("one.png", 1),
        ("two.png", 2),
        ("three.png", 3),
        ("four.png", 4),
    ] {
        large(folder.path(), name, seed);
    }
    let stored = published(
        &spec(json!([
            { "picture": "one.png", "caption": "Below it" },
            { "before_after": [
                { "picture": "one.png", "caption": "Before" },
                { "picture": "two.png", "caption": "After" }
            ] },
            { "marks": { "picture": "three.png", "marks": [[10, 10, "Here"]] } },
            { "device": { "kind": "window", "picture": "four.png" } },
            { "options": { "ask": "Which?", "choices": [
                { "title": "A", "picture": "one.png" }, { "title": "B", "picture": "two.png" }] } },
        ])),
        folder.path(),
    );
    let today = page::today(&stored).unwrap();
    assert_eq!(shared::page_picture_links(&today).len(), 4);
    // Published again from its own copy, where the files are gone.
    folder.close().unwrap();
    let again = prepare_page(&stored, Path::new("/nowhere")).unwrap().html;
    assert_eq!(
        shared::page_picture_links(&page::today(&again).unwrap()).len(),
        4
    );
}

#[test]
fn pictures_get_smaller_when_a_file_has_no_room_and_go_last_of_all() {
    use crate::visual_pages::videos::inside::{local_film, pictures_inside};
    let folder = folder();
    large(folder.path(), "one.png", 3);
    let stored = published(&spec(json!([{ "picture": "one.png" }])), folder.path());
    let today = page::today(&stored).unwrap();
    let with = |mut room: u64| (pictures_inside(today.clone(), &mut room, &local_film), room);
    let (whole, left) = with(10_000_000);
    assert!(whole.contains("src=\"data:image/png") && left < 10_000_000);
    let (smaller, _) = with(60_000);
    assert!(smaller.contains("src=\"data:image/jpeg"));
    let (none, left) = with(10);
    assert!(none.contains("src=\"data:,\"") && left == 10);
}

#[test]
fn a_small_picture_and_a_drawing_that_could_hold_a_script_stay_inside_the_page() {
    let folder = folder();
    let drawing = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"><!--{}--></svg>",
        "x".repeat(60_000)
    );
    std::fs::write(folder.path().join("map.svg"), drawing).unwrap();
    let stored = published(
        &spec(json!([{ "picture": "map.svg" }, { "picture": "example.png" }])),
        folder.path(),
    );
    assert!(stored.contains("src=\"data:image/svg+xml") && stored.contains("src=\"data:image/png"));
    assert!(crate::visual_pages::shared::page_media_links(&stored).is_empty());
    assert!(crate::visual_pages::videos::keep_picture(
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"
    )
    .is_err());
}

#[test]
fn a_page_published_again_from_its_own_copy_keeps_its_pictures() {
    let folder = folder();
    large(folder.path(), "one.png", 4);
    let stored = published(&spec(json!([{ "picture": "one.png" }])), folder.path());
    std::fs::remove_file(folder.path().join("one.png")).unwrap();
    let again = prepare_page(&stored, folder.path()).unwrap().html;
    assert_eq!(
        crate::visual_pages::shared::page_media_links(&stored),
        crate::visual_pages::shared::page_media_links(&again)
    );
    assert!(page::today(&again).is_some());
}

#[test]
fn each_way_out_gets_a_gallerys_waiting_pictures_in_its_own_form() {
    use crate::visual_pages::videos::inside::replace_pictures;
    let address = format!("/visual/video/{}/stream", "a".repeat(32));
    let html = format!(
        "<img src=\"data:x\" data-gx-full=\"{address}\" alt=\"\"><p>{address}</p><img src=\"{address}\">"
    );
    let online = replace_pictures(&html, |_, waits| {
        let shown = if waits { "" } else { "small" };
        Some((shown.to_string(), " data-gx-online=\"0\"".to_string()))
    });
    assert_eq!(
        online,
        format!("<img src=\"data:x\" data-gx-full=\"\" data-gx-online=\"0\" alt=\"\"><p>{address}</p><img src=\"small\" data-gx-online=\"0\">")
    );
    let gone = replace_pictures(&html, |_, _| None);
    assert_eq!(
        gone,
        format!(
            "<img src=\"data:x\" data-gx-full=\"\" alt=\"\"><p>{address}</p><img src=\"data:,\">"
        )
    );
}

#[test]
fn a_picture_in_a_try_is_written_out_and_the_same_one_outside_stays_beside_the_page() {
    use crate::visual_pages::shared::page_media_links;
    let folder = folder();
    large(folder.path(), "one.png", 5);
    let parts = json!([
        { "try": { "parts": [
            { "picture": "one.png" },
            { "person": { "name": "Lena Hart", "login": "lenawrites", "face": "one.png" } },
        ] } },
        { "picture": "one.png" },
    ]);
    let stored = published(&spec(parts), folder.path());
    let today = page::today(&stored).unwrap();
    let list = |html: &str| {
        let at = html.find("data-switches").unwrap();
        let end = html[at..].find("</script>").unwrap();
        html[at..at + end].to_string()
    };
    for html in [&stored, &today] {
        assert_eq!(page_media_links(html).len(), 1);
        assert!(
            !list(html).contains("/visual/video/"),
            "nothing sends it along from there"
        );
        assert_eq!(list(html).matches("data:image/").count(), 2);
    }
}

#[test]
fn a_recording_is_not_taken_where_nothing_would_send_it_along() {
    let folder = folder();
    std::fs::write(folder.path().join("clip.mp4"), b"not read").unwrap();
    let refused = |parts: serde_json::Value| page::build(&spec(parts), folder.path()).unwrap_err();
    let inside = refused(json!([{ "try": { "parts": [{ "video": "clip.mp4" }] } }]));
    assert!(inside.contains("can't be inside a \"try\""), "{inside}");
    for part in ["canvas", "example", "try"] {
        let own = refused(json!([{ (part): { "html": "<video src=\"clip.mp4\"></video>" } }]));
        assert!(own.contains("use the \"video\" part"), "{own}");
    }
}

#[test]
fn an_examples_script_comes_from_its_file_and_can_not_end_early() {
    let folder = folder();
    std::fs::write(
        folder.path().join("demo.js"),
        "say('</SCRIPT><b>');say('</script>')",
    )
    .unwrap();
    let parts = json!([{ "example": { "html": "<p>Hi</p>", "script": "demo.js" } }]);
    let stored = published(&spec(parts), folder.path());
    folder.close().unwrap();
    for html in [page::today(&stored).unwrap(), stored] {
        assert!(html.contains("say('<\\/SCRIPT><b>');say('<\\/script>')"));
        assert!(!html.contains("demo.js"));
    }
}

/// "we need headings to be a component and sub headings so they come with the numbering".
#[test]
fn headings_and_sub_headings_come_with_their_numbers() {
    let folder = folder();
    let stored = published(
        &spec(json!([
            { "heading": "What changes" },
            { "subheading": { "text": "On the phone", "what": "One row lower." } },
            { "cards": [{ "title": "A card" }] },
            { "heading": { "text": "Aside", "number": false } },
            { "heading": "What stays" },
            { "cards": [{ "title": "Another card" }] }
        ])),
        folder.path(),
    );
    let numbers: Vec<_> = crate::visual_pages::section_numbers(&stored)
        .into_iter()
        .map(|heading| (heading.number, heading.title))
        .collect();
    let named = |number: &str, title: &str| (number.to_string(), title.to_string());
    assert_eq!(
        numbers,
        [
            named("1", "What changes"),
            named("1.1", "On the phone"),
            // A card under a sub heading is a part of it.
            named("2", "What stays"),
            named("2.1", "Another card")
        ]
    );
}

/// "MEMORY" once stood in a narrow card as "MEMO" and "RY".
#[test]
fn the_names_of_a_tables_columns_stay_whole_in_a_narrow_card() {
    let folder = folder();
    let table = json!({ "table": { "columns": ["Chat", "Memory"], "rows": [["One", "0.6 MB"]] } });
    let html = page::build(
        &spec(json!([{ "cards": [{ "title": "Today", "parts": [table] }] }])),
        folder.path(),
    )
    .unwrap();
    assert!(html.contains("<table class=\"gx-p-table\">"));
    assert!(html.contains(".gx-p-table th{overflow-wrap:normal}"));
}

#[test]
fn a_drawing_can_say_that_it_has_a_phone_version() {
    let folder = folder();
    let drawn =
        |canvas: Value| page::build(&spec(json!([{ "canvas": canvas }])), folder.path()).unwrap();
    let site = drawn(json!({ "html": "<p>Home</p>", "min": 1440, "phone": true }));
    assert!(site.contains(" data-min=\"1440\" data-phone"));
    assert!(!drawn(json!({ "html": "<p>Home</p>", "min": 1440 })).contains(" data-phone"));
}

/// "we need to be able to put details inside question element".
#[test]
fn a_question_can_fold_what_only_some_want_and_show_any_part() {
    let folder = folder();
    let html = page::build(
        &spec(json!([
            { "question": {
                "ask": "Which one?",
                "note": "One line.",
                "details": "Why it matters.",
                "parts": [{ "picture": "example.png" }],
                "choices": [{ "title": "Small", "details": ["It costs less."] }, "Large"]
            } },
            { "options": { "ask": "And here?", "choices": [
                { "title": "Left", "details": [{ "table": { "columns": ["a"], "rows": [["b"]] } }] },
                { "title": "Right" }
            ] } }
        ])),
        folder.path(),
    )
    .unwrap();
    let question = &html[html.find("<gx-question ").unwrap()..html.find("</gx-question>").unwrap()];
    let before = &question[..question.find("<gx-choice").unwrap()];
    assert!(before.contains("<p>One line.</p>") && before.contains("<img "));
    assert!(before.contains("<summary>Details</summary><p>Why it matters.</p>"));
    assert!(before.contains("<b>Small</b></p><p>It costs less.</p>"));
    let card = &html[html.find("data-choice=\"Left\"").unwrap()..];
    assert!(card[..card.find("</section>").unwrap()].contains(
        "<details class=\"gx-p-details\"><summary>Details</summary><table class=\"gx-p-table\">"
    ));
}

/// A test round shows its findings in groups, each with a whole screen that scrolls in its frame.
#[test]
fn rows_have_groups_and_a_tall_picture_opens_at_its_place() {
    let folder = folder();
    let html = page::build(
        &spec(json!([{ "rows": { "ask": "Which do we fix?", "multiple": true, "choices": [
            { "title": "One", "group": "Serious", "parts": [{ "picture": { "picture": "example.png", "height": 340, "at": 87.5 } }] },
            { "title": "Two", "group": "Serious" },
            { "title": "Three", "group": "Small" }
        ] } }])),
        folder.path(),
    )
    .unwrap();
    assert_eq!(html.matches("<h3 class=\"gx-p-group\">").count(), 2);
    assert!(html.contains("style=\"max-height:340px\" data-at=\"87.5\""));
}

#[test]
fn a_part_can_be_wide_and_have_a_line_below_it() {
    let folder = folder();
    let table = json!({ "columns": ["a"], "rows": [["b"]] });
    let html = page::build(
        &spec(json!([
            { "table": table, "wide": true, "caption": "One **line**" },
            { "picture": { "picture": "example.png", "wide": true }, "caption": "Below" },
            { "details": { "parts": [{ "table": table, "wide": true, "caption": "Inside" }] } }
        ])),
        folder.path(),
    )
    .unwrap();
    assert!(html.contains("<gx-wide><table class=\"gx-p-table\">"));
    assert!(html.contains("<p class=\"gx-p-below\">One <strong>line</strong></p></gx-wide>"));
    assert!(html.contains("<p class=\"gx-p-below\">Below</p></gx-wide>"));
    assert!(html.contains("<div class=\"gx-p-under\"><table class=\"gx-p-table\">"));
    assert_eq!(html.matches("<gx-wide").count(), 2);
}

#[test]
fn switches_above_a_choice_screen_and_both_looks_of_a_drawing_share_one_state() {
    let folder = folder();
    let choices =
        json!([{ "title": "Left", "html": "<p>1</p>" }, { "title": "Right", "html": "<p>2</p>" }]);
    let html = page::build(
        &spec(json!([
            { "options": {
                "ask": "Which?",
                "across": 1,
                "switches": [{ "name": "Levels", "values": ["Six", "Three"] }],
                "choices": choices
            } },
            { "canvas": { "html": "<p>Mine</p>", "theme": "both", "height": 300 } }
        ])),
        folder.path(),
    )
    .unwrap();
    assert!(html.contains("<gx-wide class=\"gx-try\" data-switches=\"[{&quot;"));
    assert!(html.contains("gx-p-options gx-p-one\""));
    assert!(html.contains("data-height=\"300\" data-theme=\"dark\""));
    assert!(html.contains("data-height=\"300\" data-theme=\"light\""));
}

#[test]
fn a_unit_is_words_and_never_markup() {
    let folder = folder();
    let html = page::build(
        &spec(json!([
            { "amounts": { "unit": "<i>MB</i>", "rows": [["One", 5]] } },
            { "amounts": { "unit": "<i>MB</i>", "series": ["a", "b"], "rows": [["One", 5, 6]] } },
            { "share": { "unit": "<i>MB</i>", "rows": [["One", 5], ["Two", 1200]] } }
        ])),
        folder.path(),
    )
    .unwrap();
    assert!(!html.contains("<i>MB"));
    assert!(html.contains("<b>1,200 &lt;i&gt;MB&lt;/i&gt;</b>"));
}

/// A page from a newer Ghostex can have a field this one doesn't know: it is drawn without it.
#[test]
fn a_field_nobody_knows_stops_an_agent_but_never_a_reader() {
    let folder = folder();
    let stored = published(
        &spec(json!([{ "note": { "text": "Hello", "tone": "good" } }])),
        folder.path(),
    )
    .replace("\"tone\":\"good\"", "\"tone\":\"good\",\"shade\":\"soft\"");
    assert!(stored.contains("shade"));
    assert!(page::today(&stored).unwrap().contains("data-tone=\"good\""));
}
