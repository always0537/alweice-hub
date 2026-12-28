use super::*;

fn id(n: u8, ending: &str) -> String {
    format!("{}.{ending}", format!("{n:02x}").repeat(32))
}

fn paths(folder: &str, separator: char, ids: &[String]) -> Vec<PathBuf> {
    ids.iter()
        .map(|id| PathBuf::from(format!("{folder}{separator}attachments{separator}{id}")))
        .collect()
}

#[test]
fn ids() {
    for (ending, media_type) in FORMATS {
        assert_eq!(picture_media_type(&id(0xab, ending)), Some(media_type));
    }
    let good = id(0xab, "png");
    for bad in [
        "",
        "png",
        ".png",
        &good[1..],
        &format!("0{good}"),
        &good.to_uppercase(),
        &good.replace('a', "g"),
        &good.replace("png", "svg"),
        &good.replace("png", "PNG"),
        &format!("{good}.png"),
        &format!("../{good}"),
    ] {
        assert_eq!(picture_media_type(bad), None, "{bad}");
    }
}

#[test]
fn a_text_with_pictures() {
    let ids = [id(1, "png"), id(2, "jpg")];
    let (a, b) = (&ids[0], &ids[1]);
    let paths = paths("/data", '/', &ids);
    assert_eq!(with_pictures("hi", &[]), "hi");
    assert_eq!(
        with_pictures("hi", &paths),
        format!(
            "hi\n\n[Picture above, saved at: /data/attachments/{a}]\n[Picture above, saved at: /data/attachments/{b}]"
        )
    );
    assert_eq!(
        with_pictures("", &paths),
        format!(
            "[Picture above, saved at: /data/attachments/{a}]\n[Picture above, saved at: /data/attachments/{b}]"
        )
    );
}

#[test]
fn a_text_and_its_pictures_come_back_the_same() {
    let look_alike = format!(
        "[Picture above, saved at: /data/attachments/{}]",
        id(9, "png")
    );
    let five: Vec<String> = (1..=5).map(|n| id(n, "webp")).collect();
    for typed in [
        "",
        "hi",
        "two\nlines",
        "ends with lines\n\n",
        "\n",
        "看這張圖",
        &look_alike,
        &format!("{look_alike}\nand then"),
        &format!("before\n\n{look_alike}"),
    ] {
        for ids in [&five[..1], &five[..2], &five[..]] {
            for (folder, separator) in [
                ("/home/wc/.alweice-hub", '/'),
                (r"C:\Users\wc\my data [1]", '\\'),
                ("C:/Users/wc", '\\'),
            ] {
                let text = with_pictures(typed, &paths(folder, separator, ids));
                assert_eq!(split_pictures(&text), (typed, ids.to_vec()), "{text}");
            }
        }
    }
}

#[test]
fn lines_that_are_not_of_a_picture_stay() {
    let good = id(1, "png");
    for text in [
        "hi".to_string(),
        String::new(),
        format!("[Picture above, saved at: /data/attachments/{good}]\nmore"),
        format!("[Picture above, saved at: /data/attachments/{good}] more"),
        format!("see [Picture above, saved at: /data/attachments/{good}]"),
        format!("[Picture above, saved at: /data/pictures/{good}]"),
        format!("[Picture above, saved at: {good}]"),
        "[Picture above, saved at: /data/attachments/cat.png]".to_string(),
        format!("[Picture above, saved at: /data/attachments/{good}/x]"),
        format!("[picture above, saved at: /data/attachments/{good}]"),
        format!("[Picture above, saved at: /data/attachments/{good}"),
    ] {
        assert_eq!(split_pictures(&text), (text.as_str(), vec![]), "{text}");
    }
    let six: Vec<String> = (1..=6).map(|n| id(n, "png")).collect();
    let text = with_pictures("", &paths("/d", '/', &six));
    let (typed, ids) = split_pictures(&text);
    assert_eq!(
        typed,
        format!("[Picture above, saved at: /d/attachments/{}]", six[0])
    );
    assert_eq!(ids, six[1..]);
}

#[test]
fn titles_lose_the_lines_wherever_they_were_cut() {
    let ids = [id(1, "png"), id(2, "jpg")];
    for folder in ["/home/wc", r"C:\Users\wc\my data [1]"] {
        let separator = if folder.starts_with('/') { '/' } else { '\\' };
        let paths = paths(folder, separator, &ids);
        for (typed, want) in [
            ("What is this?", "What is this?"),
            ("看圖 [1]", "看圖 [1]"),
            ("", "Picture"),
        ] {
            let whole = with_pictures(typed, &paths);
            let flat = whole.replace('\n', " ");
            let squeezed = flat.replace("  ", " ");
            for text in [whole, flat, squeezed] {
                assert_eq!(title_without_pictures(&text), want, "{text}");
                // One character is left of the marker at the least, and the cut may be marked.
                let marker = text.find("[Picture").unwrap();
                for (end, _) in text.char_indices().filter(|(at, _)| *at > marker) {
                    for mark in ["…", "..."] {
                        let cut = format!("{}{mark}", &text[..end]);
                        assert_eq!(title_without_pictures(&cut), want, "{cut}");
                    }
                    // Cut just after a `]` of the folder's name, nothing tells it from a line the
                    // user typed.
                    if end > marker + 1 && !text[..end].ends_with(']') {
                        assert_eq!(title_without_pictures(&text[..end]), want, "{text} {end}");
                    }
                }
            }
        }
    }
}

#[test]
fn other_titles_stay_as_they_are() {
    for title in [
        "",
        " spaced ",
        "Fix the list [",
        "array[0]…",
        "[WIP] Picture: tidy up",
        "[Picture above, saved at: the cat] is cute",
        "Why does [Picture above, saved at: x] show?",
        "[Picture above, saved at: /home/wc/cat.png] what is it",
        "[Picture above, saved at: /home/wc/cat.png]",
    ] {
        assert_eq!(title_without_pictures(title), title);
    }
}

#[test]
fn a_long_title_full_of_brackets_stays_as_it_is() {
    for piece in ["[INFO] ready\n", "[ ", " [Picture] "] {
        let title = piece.repeat(1_000_000 / piece.len());
        assert!(title_without_pictures(&title) == title, "{piece:?}");
    }
}

#[test]
fn the_content_is_never_printed() {
    let picture = Picture {
        media_type: "image/png",
        base64: "c2VjcmV0".into(),
    };
    assert_eq!(format!("{picture:?}"), "Picture(image/png, 8)");
}
