use super::*;

fn lines(paths: &[PathBuf]) -> Vec<PlanLine> {
    let mut out = Vec::new();
    walk_plan(
        paths,
        |_| true,
        |line| {
            out.push(line);
            true
        },
    )
    .unwrap_or_else(|_| panic!("the reader never goes away here"));
    out
}

#[test]
fn a_plan_counts_files_and_links_but_not_folders_or_errors() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("sub/a.bin"), b"12345").unwrap();
    fs::write(root.join("b.bin"), b"12").unwrap();
    let got = lines(&[root.clone(), t.path().join("gone")]);
    let PlanLine::Tops(tops) = &got[0] else {
        panic!("{got:?}")
    };
    assert_eq!(tops[0].kind, Some(TransferKind::Dir));
    assert_eq!(tops[0].trash, Some(true));
    assert_eq!(tops[1].error.as_ref().unwrap().code, ItemCode::ItemGone);
    let rels: Vec<_> = got[1..got.len() - 1]
        .iter()
        .map(|l| match l {
            PlanLine::Item(i) => (i.top, i.rel.as_str(), i.kind),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        rels,
        vec![
            (0, "", Some(TransferKind::Dir)),
            (0, "b.bin", Some(TransferKind::File)),
            (0, "sub", Some(TransferKind::Dir)),
            (0, "sub/a.bin", Some(TransferKind::File)),
        ]
    );
    assert_eq!(got.last(), Some(&PlanLine::End { files: 2, bytes: 7 }));
}

#[test]
fn the_walk_stops_when_the_reader_goes_away() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..10 {
        fs::write(t.path().join(format!("{i}.txt")), b"x").unwrap();
    }
    let mut sent = 0;
    let done = walk_plan(
        &[t.path().to_path_buf()],
        |_| true,
        |_| {
            sent += 1;
            sent < 3
        },
    );
    assert!(done.is_err());
    assert_eq!(sent, 3);
}

#[test]
fn lines_are_sent_in_the_shapes_of_i1() {
    let tops = PlanLine::Tops(vec![Top {
        path: "/x/gone".into(),
        name: "gone".into(),
        kind: None,
        trash: None,
        error: Some(ItemError::gone()),
    }]);
    assert_eq!(
        serde_json::to_value(&tops).unwrap(),
        serde_json::json!({"top": [{"path": "/x/gone", "name": "gone",
            "error": {"code": "ITEM_GONE", "message": "This item is no longer here."}}]})
    );
    let mut dir = PlanItem::new(0, String::new());
    dir.kind = Some(TransferKind::Dir);
    dir.mtime = Some(5);
    dir.mode = Some(None);
    assert_eq!(
        serde_json::to_value(PlanLine::Item(dir)).unwrap(),
        serde_json::json!({"top": 0, "rel": "", "kind": "dir", "mtime": 5, "mode": null})
    );
    assert_eq!(
        serde_json::to_value(PlanLine::End { files: 1, bytes: 2 }).unwrap(),
        serde_json::json!({"end": true, "files": 1, "bytes": 2})
    );
}
