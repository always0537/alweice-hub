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
                assert_eq!(title_without_attachments(&text), want, "{text}");
                // One character is left of the marker at the least, and the cut may be marked.
                let marker = text.find("[Picture").unwrap();
                for (end, _) in text.char_indices().filter(|(at, _)| *at > marker) {
                    for mark in ["…", "..."] {
                        let cut = format!("{}{mark}", &text[..end]);
                        assert_eq!(title_without_attachments(&cut), want, "{cut}");
                    }
                    // Cut just after a `]` of the folder's name, nothing tells it from a line the
                    // user typed.
                    if end > marker + 1 && !text[..end].ends_with(']') {
                        assert_eq!(
                            title_without_attachments(&text[..end]),
                            want,
                            "{text} {end}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn titles_lose_the_lines_of_files() {
    let picture = with_pictures("", &paths("/data", '/', &[id(1, "png")]));
    for (files, name) in [
        (
            &[r"C:\app\log [v2].txt", r"C:\app\app.log"][..],
            "log [v2].txt",
        ),
        (&["/home/wc/a [1] b.log"], "a [1] b.log"),
        (&[r"\\nas\share\報告.pdf", "D:/x"], "報告.pdf"),
        (&[r"/srv/odd\name"], r"odd\name"),
    ] {
        let lines: Vec<String> = files.iter().map(|f| format!("[File: {f}]")).collect();
        let lines = lines.join("\n");
        for last in ["", &format!("\n\n{picture}")] {
            for (typed, want) in [
                ("", name),
                ("Why does it fail?\n\n", "Why does it fail?"),
                ("[File: /my/own] is it\n\n", "[File: /my/own] is it"),
            ] {
                let whole = format!("{typed}{lines}{last}");
                let flat = whole.replace('\n', " ");
                let squeezed = flat.replace("  ", " ");
                for text in [&whole, &flat, &squeezed] {
                    assert_eq!(title_without_attachments(text), want, "{text}");
                }
            }
        }
    }
}

#[test]
fn the_line_of_a_file_starts_or_ends_a_text() {
    for (text, starts, ends) in [
        (r"[File: C:\app\log [v2].txt]", true, true),
        ("[File: /a.txt]\n[File: D:/b]", true, true),
        ("look\n\n[File: \\\\nas\\a b.log]", false, true),
        ("[File: /a.txt]\nis it", true, false),
        ("look\n[File: /a.txt]\n", false, false),
        ("see [File: /a.txt]", false, false),
        ("[File: a.txt]", false, false),
        ("[File: /a.txt", false, false),
        ("", false, false),
    ] {
        assert_eq!(
            (starts_with_file(text), ends_with_file(text)),
            (starts, ends),
            "{text}"
        );
    }
}

#[test]
fn titles_cut_in_the_line_of_a_file_have_no_path() {
    let lines = r"[File: C:\app\log [v2].txt] [File: /home/wc/app.log]";
    let first = lines.find("] [").unwrap() + 1;
    for (end, _) in lines.char_indices().skip(2) {
        for mark in ["", "…", "..."] {
            let cut = format!("{}{mark}", &lines[..end]);
            // Just after the `]` in the name, nothing tells it from the end of the line.
            if lines[..end].ends_with("[v2]") {
                continue;
            }
            let want = if end < first { "" } else { "log [v2].txt" };
            assert_eq!(title_without_attachments(&cut), want, "{cut}");
            assert_eq!(title_without_attachments(&format!("Why? {cut}")), "Why?");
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
        "[File: notes.txt]",
        "[File: /home/wc/cat.png] what is it",
        "[File: /home/wc/cat.png]\nwhat is it",
        "See[File: /home/wc/cat.png]",
    ] {
        assert_eq!(title_without_attachments(title), title);
    }
}

#[test]
fn a_long_title_full_of_brackets_stays_as_it_is() {
    for piece in [
        "[INFO] ready\n",
        "[ ",
        " [Picture] ",
        "[File: ab ",
        "[File: /a] b ",
    ] {
        let title = piece.repeat(1_000_000 / piece.len());
        assert!(title_without_attachments(&title) == title, "{piece:?}");
    }
    let title = "[File: /a]\n".repeat(100_000) + "b";
    assert!(title_without_attachments(&title) == title);
}

#[test]
fn the_content_is_never_printed() {
    let picture = Picture {
        media_type: "image/png",
        base64: "c2VjcmV0".into(),
    };
    assert_eq!(format!("{picture:?}"), "Picture(image/png, 8)");
}
