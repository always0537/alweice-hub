-- trash_roots: every trash folder this Hub has made (PRD-38). A trash folder can be in the data
-- folder, in the home folder or at the top of another drive (ADR-38-1), so the paths Hub keeps to
-- itself are read from here rather than from a naming rule. The trash (PRD38-S2) adds a row when
-- it makes a folder.
--   root: the trash folder, as an absolute path.
CREATE TABLE trash_roots (
    root TEXT PRIMARY KEY
);
