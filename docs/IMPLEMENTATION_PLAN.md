# Implementation plan: Contacts for Linux Mint

Dec 20, 2026 · derived from [THE_PLAN.md](THE_PLAN.md)

This document turns THE_PLAN.md into milestones that can each be built by a separate
developer (or Claude session) without the context of the others. Read **Part A**
(shared rules) before starting any milestone, then only the milestone you work on.

THE_PLAN.md stays the source of truth for *what* we build. This document decides *how*,
fixes the details THE_PLAN.md left open, and records the remaining open questions in
**Part C**.

---

## Part A: Shared rules for every milestone

### A.1 Ground rules

- **FritzMonitor is not changed.** The FritzMonitor integration from THE_PLAN.md (old M2,
  `LinuxContactsSource`) is postponed until Jonny decides to do it. We still build the
  D-Bus API exactly as specified so that integration is a small, separate job later.
  FritzMonitor's source (repo `Juergen74/FritzMonitor`) may be *read* to port rules.
- **Repository:** all code lives in `Juergen74/Contacts` (private). One Cargo workspace at
  the repo root.
- **Never commit real contact data.** Jonny's Apple Contacts export is private. Tests use
  synthetic fixtures only (made-up names, `+49 30 555-01xx` style numbers).
- **Target platform:** Linux Mint 22.x = Ubuntu 24.04 (noble): GTK 4.14, libadwaita 1.5,
  blueprint-compiler 0.12. Never use an API newer than that (`gtk4` feature `v4_14`,
  `libadwaita` feature `v1_5`, nothing higher).
- **Rust:** latest stable via rustup (the build container ships 1.97). Edition 2021.
  Don't depend on Ubuntu's packaged rustc (1.75, too old for gtk-rs).
- **Crate versions:** use the latest stable release of each crate at implementation time
  and commit `Cargo.lock`. Add new dependencies only when they clearly save work; list
  them in the milestone notes.

### A.2 Workspace layout (created in M1, filled by later milestones)

```
Cargo.toml                  workspace, shared [workspace.dependencies] and lints
crates/vcard-lite/          vCard parser/writer, no other workspace deps          (M1)
crates/contacts-core/       model, phone keys, folder store, search, config       (M2)
crates/contacts-cli/        binary `contacts-cli`                                 (M3)
crates/contactsd/           binary `contactsd`, D-Bus lookup service              (M4)
crates/contacts-app/        binary `contacts`, GTK4/libadwaita window             (M5–M7)
data/                       desktop file, icons, D-Bus service, systemd unit,
                            metainfo                                               (M8)
tests/fixtures/             shared synthetic .vcf fixtures                         (M1+)
docs/                       plans, API doc, per-milestone notes
.github/workflows/ci.yml    fmt + clippy + tests on ubuntu-24.04                    (M1)
```

M1 creates **all five crates** as compiling stubs (`fn main() {}` / empty `lib.rs`) and
the CI workflow, so later milestones never need to fight over the workspace manifest.

### A.3 Coding conventions

- Libraries (`vcard-lite`, `contacts-core`) use `thiserror` error enums; binaries use
  `anyhow`. No `unwrap()`/`expect()` on data read from disk or the bus.
- `#![forbid(unsafe_code)]` in every crate.
- `cargo fmt` clean, `cargo clippy --workspace --all-targets -- -D warnings` clean.
- Logging with `tracing` + `tracing-subscriber` (env filter `CONTACTS_LOG`, default `info`).
- All user-visible strings in the GTK app go through gettext (`gettext-rs`, domain
  `contacts`) from M5 on, so a German translation can be added in M8. CLI and daemon
  messages stay English.
- Unit tests next to the code; integration tests in each crate's `tests/`.
- Public items in libraries get a one-line doc comment.

### A.4 Data locations (respect XDG variables, fall back to these)

| What | Path | Mode |
| --- | --- | --- |
| Contacts store | `$XDG_DATA_HOME/contacts/` = `~/.local/share/contacts/` | dir 700, files 600 |
| Config | `$XDG_CONFIG_HOME/contacts/config.toml` | 600 |
| Photo cache (daemon) | `$XDG_CACHE_HOME/contacts/photos/` | dir 700 |

Every binary also accepts `--store <DIR>` (and the env var `CONTACTS_STORE`) to override
the store folder; tests always use a temp dir.

`config.toml` (all keys optional):

```toml
default_country_code = "49"   # used for numbers with a national 0 prefix
sort_order = "family"          # "family" (Apple default) or "given"
display_order = "given_first"  # "given_first" or "family_first"
me_uid = "…"                   # My Card
```

### A.5 Identifiers

| What | Value |
| --- | --- |
| D-Bus name of the lookup service | `io.github.juergen74.Contacts` |
| Object path | `/io/github/juergen74/Contacts` |
| Interface | `io.github.juergen74.Contacts1` |
| GTK application ID / desktop file | `io.github.juergen74.Contacts.App` (see open question C.2) |
| Binaries | `contacts` (window), `contactsd` (service), `contacts-cli` |

### A.6 Workflow per milestone

1. Branch from the latest `main`. Read this Part A, your milestone, and the notes files
   in `docs/milestones/` of the milestones yours depends on.
2. Install build deps (Ubuntu 24.04):
   `sudo apt-get install -y libgtk-4-dev libadwaita-1-dev blueprint-compiler xvfb dbus gettext`
3. Implement, keep CI green: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace` (GUI smoke tests under `xvfb-run`, D-Bus tests under `dbus-run-session`).
4. Write `docs/milestones/MN.md` (N = your milestone number): what was built, how to try
   it, deviations from this plan, new dependencies, and open questions. Do **not** edit
   this plan file except to fix an outright error; record disagreements in your notes file.
5. Open a PR to `main` titled `MN: <title>`, wait for CI, squash-merge when every
   acceptance criterion is met. If a criterion cannot be met, merge only if the rest is
   solid and the gap is written up in your notes file as an open question.

### A.7 Dependency graph

```
M1 vcard-lite + workspace
 └─ M2 contacts-core
     ├─ M3 contacts-cli
     ├─ M4 contactsd (D-Bus lookup)
     └─ M5 read-only window
         └─ M6 editing
             └─ M7 import/export UI, My Card, shortcuts, ShowContact   (also needs M4)
                 └─ M8 packaging (.deb)
```

M3, M4 and M5 can run in parallel once M2 is merged. Everything else is sequential.

---

## Part B: Milestones

### M1: Workspace, CI and the `vcard-lite` crate

**Goal.** A robust, well-tested vCard reader/writer that understands everything Apple
Contacts exports, plus the workspace skeleton and CI that every later milestone uses.

**Depends on.** Nothing.

**Scope.**

1. Workspace `Cargo.toml` with members for all five crates (A.2) as compiling stubs,
   `[workspace.dependencies]`, `[workspace.lints]` (`unsafe_code = "forbid"`), `rust-toolchain.toml`
   (`channel = "stable"`), root `.gitignore` (`/target/`, `.DS_Store`). Remove the committed
   `.DS_Store` file.
2. `.github/workflows/ci.yml` on `ubuntu-24.04`: install the apt packages from A.6,
   `dtolnay/rust-toolchain@stable` with clippy and rustfmt, cache with `Swatinem/rust-cache`,
   then fmt, clippy and `dbus-run-session -- xvfb-run -a cargo test --workspace`.
3. `crates/vcard-lite` (no dependency on other workspace crates; allowed deps: `thiserror`,
   `base64`):
   - **Data model:** `VCard { properties: Vec<Property> }`;
     `Property { group: Option<String>, name: String /* upper-cased */, params: Vec<Param>, value: String /* raw, still escaped */ }`;
     `Param { name: String /* upper-cased */, values: Vec<String> }`. Helper accessors:
     `get(name)`, `get_all(name)`, `param(name)`, `has_type("CELL")` (case-insensitive,
     handles `TYPE=a,b`, repeated `TYPE=`, and vCard 2.1 bare params like `TEL;HOME;VOICE`).
   - **Reading** `parse(&[u8]) -> Result<Vec<VCard>, ParseError>` (lenient: skips garbage
     between cards, drops a card without `END:VCARD` at EOF, like FritzMonitor):
     UTF-8 BOM; CRLF and LF; line unfolding (leading space or tab); vCard 2.1
     quoted-printable with soft line breaks; Latin-1 fallback for invalid UTF-8 (per
     property value, same rule as FritzMonitor's `toUtf8`); quoted parameter values
     containing `:` and `;`; group prefixes (`item1.TEL`).
   - **Value helpers:** `unescape_text` (`\n`/`\N` → newline, `\,` `\;` `\\`),
     `split_structured` (split on unescaped `;`, then unescape each component; used for
     `N` and `ADR`), `split_list` (unescaped `,`, for `CATEGORIES`/`NICKNAME`),
     `escape_text`.
   - **Binary values:** `decode_binary(&Property) -> Option<(Vec<u8>, Option<String> /* mime */)>`
     for v3 `ENCODING=b`/`BASE64` + `TYPE=JPEG` and v4 `data:image/jpeg;base64,…` URIs
     (whitespace inside base64 ignored).
   - **Writing** `write_v4(&VCard) -> String` and `write_v3(&VCard) -> String`: CRLF line
     endings, fold at 75 octets without splitting a UTF-8 sequence, `VERSION` line right
     after `BEGIN`, parameter values quoted when they contain `:`, `;` or `,`. Photos as
     `data:` URI in v4 and `ENCODING=b;TYPE=JPEG` in v3. Property groups are kept.
4. Synthetic fixtures in `tests/fixtures/`:
   - `apple-export.vcf`: at least 8 cards in the exact style of an Apple Contacts 3.0
     export: `PRODID:-//Apple Inc.//macOS …//EN`, `N`/`FN`, `ORG:Company;Department`,
     `item1.TEL;type=pref:…` + `item1.X-ABLabel:_$!<Mobile>!$_` and custom labels
     (`item2.X-ABLabel:Ferienhaus`), `TEL;type=CELL;type=VOICE;type=pref`, `EMAIL;type=INTERNET;type=HOME`,
     `item3.ADR;type=HOME:;;Musterstr. 1;Berlin;;10115;Deutschland` + `item3.X-ABADR:de`,
     `BDAY:1980-04-01`, `BDAY;X-APPLE-OMIT-YEAR=1604:1604-03-15` (birthday without year),
     `NOTE` with `\n`, `X-ABShowAs:COMPANY` company card, `PHOTO;ENCODING=b;TYPE=JPEG:` with a
     real tiny JPEG folded over several lines, `X-ABUID`, `UID`, `CATEGORIES`, a shared family
     landline on two cards, a card with umlauts (Jürgen Müller, Größe), and one card with a
     number like `**610`.
   - `legacy-21.vcf`: the vCard 2.1 cases from FritzMonitor's `tests/CoreTests.cpp`
     (quoted-printable soft breaks, Latin-1 `N`, `PHOTO;ENCODING=BASE64`).
   - `v4.vcf`: a few vCard 4.0 cards (`TEL;VALUE=uri:tel:+49…`, `TEL;TYPE="voice,cell"`,
     `PHOTO:data:…`).

**Out of scope.** Mapping to a contact model (that's M2), phone normalization.

**Acceptance criteria.**

- `cargo test -p vcard-lite` passes; CI is green on the PR.
- All three fixtures parse; every card in them is found with the right property count.
- Round trip: `parse(write_v4(card)) == card` for every fixture card, modulo the
  `VERSION` value; same for `write_v3`. Photos survive byte-for-byte.
- Folding: no written line exceeds 75 octets, and a 4-byte emoji at the fold point stays intact.
- The parser never panics on arbitrary input (a `proptest` or simple fuzz-style test with
  random bytes and random mutations of the fixtures).

**Tests to write.** Table tests for each reading feature above, the FritzMonitor 2.1
cases (names decode to `Jürgen Müller`, `Anna Müller`, `Jörg Größe`), escape/unescape
round trip, `has_type` variants, base64 photo decode, writer folding, round trips.

---

### M2: `contacts-core`: model, phone keys, folder store, search

**Goal.** Everything the window, the CLI and the daemon share, with no GTK dependency.

**Depends on.** M1 (read `docs/milestones/M1.md`).

**Scope.**

1. **Contact model** (`model.rs`):
   ```rust
   pub struct Contact {
       pub uid: String,
       pub kind: Kind,                     // Person | Organization (X-ABShowAs:COMPANY or KIND:org)
       pub name: Name,                     // prefix, given, middle, family, suffix
       pub nickname: String,
       pub organization: String, pub department: String, pub job_title: String,
       pub phones: Vec<Labeled<String>>,
       pub emails: Vec<Labeled<String>>,
       pub urls: Vec<Labeled<String>>,
       pub addresses: Vec<Labeled<Address>>, // po_box, extended, street, locality, region, postal_code, country
       pub birthday: Option<PartialDate>,    // year optional (Apple 1604 / X-APPLE-OMIT-YEAR, v4 --MMDD)
       pub dates: Vec<Labeled<PartialDate>>, // anniversaries etc.
       pub note: String,
       pub photo: Option<Photo>,             // bytes + mime
       pub categories: Vec<String>,
       pub extra: Vec<vcard_lite::Property>, // everything not modelled, kept for lossless save
   }
   pub struct Labeled<T> { pub label: Label, pub value: T, pub preferred: bool }
   pub enum Label { Mobile, Iphone, Home, Work, Main, HomeFax, WorkFax, Pager, Other, Custom(String) }
   ```
   - `Contact::from_vcard(&VCard)` and `Contact::to_vcard(&self) -> VCard`.
   - Labels: map `TYPE` values (`CELL`, `HOME`, `WORK`, `FAX`, `PAGER`, `MAIN`, `IPHONE`, …)
     and Apple `itemN.X-ABLabel` (`_$!<Mobile>!$_`, `_$!<Home>!$_`, `_$!<Work>!$_`, `_$!<Main>!$_`,
     `_$!<HomeFAX>!$_`, `_$!<WorkFAX>!$_`, `_$!<Pager>!$_`, `_$!<Other>!$_`, `_$!<Anniversary>!$_`,
     `_$!<HomePage>!$_`; anything else is `Custom`). `pref` → `preferred`.
   - Writing: modelled fields first, `Custom` labels as `itemN.` + `X-ABLabel` (Apple can
     read them back), then `extra` unchanged. A contact read and written without edits
     must keep every property (`extra` catches the rest).
   - Missing `UID`: generate a UUID v4 (`uuid` crate) on import.
   - `display_name(&Config)`: `FN` if present, else name parts in `display_order`,
     else organization, else first email, else first phone, else `"No Name"`.
   - `lookup_name()`: the name FritzMonitor would show: `FN`, else `"Given Family"`
     from `N`, else organization; empty means "not listed in lookups". Port the exact
     FN/N rules from FritzMonitor `VCardContacts.cpp` (`unescapeName`, `nameFromStructuredName`:
     escaped newlines become spaces, whitespace trimmed).
2. **Phone keys** (`phone.rs`): `match_key(number: &str, country_code: &str) -> Option<String>`,
   a line-by-line port of FritzMonitor `src/core/PhoneNumber.cpp` (`germanMatchKey`), with
   `"49"` replaced by the configured country code (strip `+CC(0)` / `00CC(0)`). Also strip
   a leading `tel:` (case-insensitive). Every FritzMonitor test case must hold for `"49"`:

   | Input | Key |
   | --- | --- |
   | `(030) 555-0123` | `+49305550123` |
   | `+49 30 5550123` | `+49305550123` |
   | `0049 30 5550123` | `+49305550123` |
   | `+49 (0)30 5550123` | `+49305550123` |
   | `0049 (0)30 5550123` | `+49305550123` |
   | `0043 30 5550123` | `+43305550123` |
   | `5550123` | `5550123` |
   | `**610`, `anonymous`, `00`, `` | none |

   Plus `join_names(&[String]) -> String`, a port of `CallPresentation::joinContactNames`
   (up to 3 names joined with `" / "`, then `" +N"`), for the CLI.
3. **Phone index** (`index.rs`): `PhoneIndex::build(contacts, country_code)` →
   `BTreeMap<String /* key */, Vec<Match>>` where `Match { uid, name, organization, label }`,
   names in **contact order** (contacts sorted by file name, then phones in card order),
   duplicate names per key removed (same as FritzMonitor). `names_by_key() -> HashMap<String, Vec<String>>`
   is exactly what `GetAllNumbers` returns.
4. **Folder store** (`store.rs`):
   - `Store::open(dir)`: creates the dir with mode 700 if missing; refuses to start (clear
     error) if the dir is a symlink to somewhere world-writable.
   - `load_all() -> (Vec<Contact>, Vec<LoadError>)`: reads every `*.vcf` (skips dotfiles,
     `.tmp`, subfolders); one broken file is reported but never stops the rest. A file
     with several cards loads all of them (but the store itself writes one card per file).
   - File name for a contact: `<uid>.vcf` if the UID matches `^[A-Za-z0-9._-]{1,200}$`,
     else the UID with every other byte replaced by `_`, plus `-2`, `-3`… on collision.
     The store keeps a `uid → path` map; the UID inside the file is authoritative.
   - `save(&Contact)`: write vCard 4.0 to `.<name>.tmp` in the same dir (mode 600),
     `fsync`, `rename` over the target, `fsync` the dir.
   - `delete(uid)`: removes the file (the GTK app moves to trash itself instead, see M6).
   - `import(bytes, on_conflict: Replace | Skip | KeepBoth) -> ImportReport` (added,
     replaced, skipped, failed). Default `Replace` (re-exporting from the Mac updates contacts).
     Matching is by UID; `KeepBoth` gives the import a new UID.
   - `export(uids, Version::V3 | V4) -> String` (multi-card file).
5. **Search and sort** (`search.rs`, `sort.rs`):
   - `fold(s)`: lowercase + strip diacritics (`ä→a`, `ß→ss`, …; use `unicode-normalization`).
   - `matches(contact, query)`: every whitespace-separated query word must match a prefix of
     a word in given/family/nickname/organization/emails, or (if the word has ≥3 digits) be
     a substring of a phone's digit-only form, with a leading `0` also tried as `+49`.
   - `sort_key(contact, &Config)`: per `sort_order` (Apple default: family name, then given;
     organizations by company name), folded, ties broken by uid.
   - `section_letter(contact)`: first char of the sort key upper-cased after folding,
     `A`–`Z`; anything else is `#` (sorted last, like Apple).
6. **Config** (`config.rs`): load `config.toml` (A.4) with `serde` + `toml`; missing file
   or keys mean defaults; `save()` writes atomically. `Paths` helper resolves the XDG
   locations and the `--store`/`CONTACTS_STORE` override.
7. **Photo helper** (`photo.rs`): `normalize_photo(bytes) -> Photo`: decode (`image`
   crate, jpeg + png only), center-crop to square, downscale to ≤512 px, encode JPEG q85.

**Out of scope.** D-Bus, GTK, file watching.

**Acceptance criteria.**

- `cargo test -p contacts-core` passes, CI green.
- Every row of the phone table passes; the FritzMonitor vCard test cases from
  `tests/CoreTests.cpp` (including `"Example, Jörg / Other"` and `"B / C / D +2"`)
  pass when run through `Store::import` + `PhoneIndex` + `join_names`.
- `apple-export.vcf` imports into a temp store as one file per card with mode 600 in a
  700 dir; re-loading yields contacts equal to the imported ones; labels, custom labels,
  birthdays with and without year, photo, note and categories are all correct.
- Lossless: for each fixture card, `from_vcard → to_vcard` keeps every property
  (compare property multisets, ignoring `VERSION`, `PRODID` and regenerated `itemN` numbering).
- A crash-safety test shows that a failed write (simulate by making the temp file
  unwritable) leaves the old file intact.
- Search: `"mül"` finds Müller, `"muller"` finds Müller, `"0305550"` finds by phone,
  `"jürgen mü"` matches two words; section of "Ölbaum" is `O`, of "123 Taxi" is `#`.

**Tests to write.** Unit tests for each module, an integration test
`tests/import_lookup.rs` that imports all fixtures and checks lookups, a load test that
generates 5,000 synthetic contacts and asserts `load_all` + `PhoneIndex::build` finish
in under 1 s in release mode (mark `#[ignore]` for debug runs, run it in CI with `--release`).

---

### M3: `contacts-cli`

**Goal.** A scriptable command line tool for importing, exporting, listing and looking
up contacts. It works directly on the store, so it is useful before the daemon exists.

**Depends on.** M2.

**Scope.** Binary `contacts-cli` with `clap` (derive). Global `--store <DIR>`.

| Command | Behaviour |
| --- | --- |
| `import <FILE>… [--on-conflict replace\|skip\|keep-both]` | Imports one or more .vcf files (`-` = stdin); prints the report (added/replaced/skipped/failed); exit 1 if any card failed |
| `export [--uid <UID>…] [--v3\|--v4] [-o FILE]` | Exports selected or all contacts; default v3 (best for Apple Contacts), stdout if no `-o` |
| `list [--json]` | One line per contact: `uid<TAB>display name<TAB>first phone`, sorted like the app; `--json` prints an array of `{uid, name, organization, phones:[{label,number}], emails:[…]}` |
| `lookup <NUMBER> [--all] [--bus]` | Prints the joined name (`join_names`) or nothing with exit 1 if unknown; `--all` prints one name per line; `--bus` asks `contactsd` via D-Bus (`LookupNumber`) instead of reading the store, so the API can be tested from a terminal (feature-gated until M4 is merged: if M4 is not there yet, ship without `--bus` and note it) |
| `search <QUERY> [--limit N]` | Same matching as the app; prints like `list` |
| `show <UID>` | Pretty-prints one contact (all fields) |

**Acceptance criteria.**

- `contacts-cli --store /tmp/s import tests/fixtures/apple-export.vcf` then
  `contacts-cli --store /tmp/s lookup "030 555-0123"` prints the expected name.
- `export --v3` of the imported store re-imports into a fresh store with equal contacts.
- Exit codes: 0 success, 1 "not found"/partial failure, 2 usage error (clap default).
- `--help` for every subcommand has a one-line description and an example.

**Tests to write.** Integration tests with `assert_cmd` + `tempfile` for every command,
including stdin import, `--json` output parsed with `serde_json`, and unknown-number exit 1.

**Note.** If M4 is already merged when you start, implement `--bus` with the `zbus`
blocking API and test it under `dbus-run-session` by starting `contactsd` against a temp store.

---

### M4: `contactsd`: the D-Bus lookup service

**Goal.** A small always-available user service that FritzMonitor (later) and the CLI
use to turn a number into names, with a change signal. Interface exactly as in THE_PLAN.md.

**Depends on.** M2.

**Scope.**

1. Binary `contactsd` (tokio runtime, `zbus` with the `tokio` feature, `notify` +
   `notify-debouncer-full`). Args: `--store`, `--session` (default) / `--address <ADDR>`
   for tests, `--replace` (take over the name), `-v`.
2. On start: load the store and config, build `PhoneIndex`, request the bus name
   `io.github.juergen74.Contacts` (fail with a clear message and exit 1 if taken and no
   `--replace`), serve object `/io/github/juergen74/Contacts`.
3. Interface `io.github.juergen74.Contacts1`:

   | Member | Signature | Behaviour |
   | --- | --- | --- |
   | `GetAllNumbers()` | → `a{sas}` | `PhoneIndex::names_by_key()`; empty lookup names excluded |
   | `LookupNumber(number)` | `s` → `as` | names for `match_key(number)`; empty array if unknown or unmatchable |
   | `LookupNumberDetailed(number)` | `s` → `aa{sv}` | per match: `uid` s, `name` s, `organization` s, `label` s (`mobile`, `home`, `work`, `main`, `iphone`, `home_fax`, `work_fax`, `pager`, `other`, or the custom text), `photo_path` s (absolute path in the photo cache, written on demand as `<sanitized-uid>.jpg`, mode 600; empty if no photo) |
   | `Search(query, limit)` | `su` → `aa{sv}` | `uid`, `name`, `organization`, `phones` as, `emails` as; `limit` 0 = 50 |
   | `ShowContact(uid)` | `s` → () | spawns `contacts --show-contact <uid>` (path from `CONTACTS_APP_BIN` or `$PATH`); error `io.github.juergen74.Contacts1.Error.NotFound` if the uid is unknown, `…Error.Failed` if the app can't start |
   | `ContactsChanged` | signal `t` | emitted after every reload that changed the index or any contact, with the new generation |
   | `Version` | property `u` | `1` |
   | `Generation` | property `t` | current generation, starts at 1, +1 per reload; emits PropertiesChanged |

4. File watching: watch the store dir (non-recursive), debounce 250 ms, reload all
   contacts (cheap at this size), rebuild the index, bump the generation and emit
   `ContactsChanged` only if something actually changed (compare a hash of the loaded
   contacts). Ignore dotfiles and `.tmp` files. Also reload on SIGHUP. If the store dir
   doesn't exist yet, create it.
5. Shutdown cleanly on SIGTERM/SIGINT. Optional idle exit is **not** wanted: the service
   should stay up so lookups are instant.
6. `data/io.github.juergen74.Contacts.service` (D-Bus activation file, `Exec=/usr/bin/contactsd`,
   `SystemdService=contactsd.service`) and `data/contactsd.service` (systemd user unit,
   `Type=dbus`, `BusName=io.github.juergen74.Contacts`, `Restart=on-failure`). M8 installs them.
7. `docs/DBUS_API.md`: full API reference with `busctl` and `gdbus` examples, the
   matching rules, and a section "Integrating a client such as FritzMonitor" (fetch
   `GetAllNumbers` at start, cache, refetch on `ContactsChanged`, fall back if the name
   has no owner). This is the contract for the later FritzMonitor work.

**Out of scope.** Editing over D-Bus (the window writes files directly), any change to FritzMonitor.

**Acceptance criteria.**

- Under `dbus-run-session`, with a temp store holding `apple-export.vcf`:
  `busctl --user call io.github.juergen74.Contacts /io/github/juergen74/Contacts io.github.juergen74.Contacts1 LookupNumber s "030 555-0123"`
  returns the right name (adjust to the fixture's numbers).
- Copying a new .vcf into the store makes `ContactsChanged` fire within 1 s and the
  new number resolves; deleting it makes it disappear. Writing an identical file does not
  fire the signal.
- `GetAllNumbers` on 5,000 synthetic contacts answers in under 50 ms (release build).
- A shared number returns both names in contact order.
- `**610` and `anonymous` return empty arrays, never errors.

**Tests to write.** Put the service in a `lib.rs` (`serve(conn, store, config)`), so
integration tests can (a) run it over a zbus peer-to-peer connection on a socket pair
without a bus, and (b) under `dbus-run-session` against the real session bus, including
signal reception with a zbus proxy and a file-change test with a timeout.

---

### M5: Read-only window

**Goal.** The Apple-Contacts-style window, showing and searching contacts. No editing yet.

**Depends on.** M2. (Read `docs/milestones/M2.md`.)

**Scope.**

1. Crate `contacts-app`, binary `contacts`, `adw::Application` with ID
   `io.github.juergen74.Contacts.App`, flag `HANDLES_COMMAND_LINE` (options
   `--store <DIR>` and `--show-contact <UID>`, forwarded to the running instance).
   UI in Blueprint files compiled by gtk-rs' `blueprint` template feature
   (`#[template(file = "….blp")]`), resources via `glib-build-tools`.
2. **Layout** (THE_PLAN.md "UI and features"): an outer `AdwNavigationSplitView`
   (sidebar: groups) whose content is an inner `AdwNavigationSplitView` (list | card).
   `AdwBreakpoint`s: below ~800 px collapse the outer view, below ~500 px collapse the
   inner one too, with back navigation like Contacts on iPad.
   - **Sidebar:** "All Contacts" (only entry in v1, with count). Groups come in v2, but
     use a `GtkListBox` with the `navigation-sidebar` style so they slot in later.
   - **List:** `GtkSearchEntry` on top (Ctrl+F focuses it), `GtkListView` over
     `GtkFilterListModel → GtkSortListModel` with a **section sorter** by
     `section_letter` and a header factory, giving sticky letter headers A, B, C … #.
     Rows: display name (organization in bold if it's a company card, Apple-style),
     My Card shows a small "me" tag (read from `me_uid`).
     Empty states with `AdwStatusPage`: no contacts ("Import your contacts with Ctrl+I"
     text, button disabled until M7) and no search results.
   - **Card:** `AdwClamp` + scrolled column: big `AdwAvatar` (photo or initials, size 96),
     name, job title · department · company, then quick buttons (Call → `tel:`, Mail →
     `mailto:`, Copy) opened with `gtk::UriLauncher`; below, `AdwPreferencesGroup`s with
     `AdwActionRow`s for phones, emails, URLs, addresses (with "Show on map" → OpenStreetMap
     URL), birthday (localized date, "no year" handled), dates, note, categories.
     Each row shows the label as subtitle and has a copy button. Click on a phone row = call.
3. **Model glue:** a GObject wrapper `ContactObject` around `contacts_core::Contact`
   with properties needed by the list (display name, sort key, section letter, uid).
   Keep logic in `contacts-core`; the app only adapts it.
4. **Live reload:** `gio::FileMonitor` on the store dir; on change, reload changed files
   (or everything, debounced 250 ms) and update the list store in place, keeping the
   selection.
5. Window size and pane state remembered in `$XDG_STATE_HOME/contacts/window.toml`
   (no GSettings schema needed for a .deb-less dev run).
6. A hidden `--smoke-test` flag: builds the window with the given store, selects the first
   contact, renders one frame, then quits with exit 0. Used by CI under `xvfb-run`.

**Acceptance criteria.**

- `cargo run -p contacts-app -- --store <dir with imported apple-export.vcf>` shows the
  three panes, letter headers, and cards with all fields of the fixture contacts.
- Typing in search filters instantly; umlaut-insensitive (`muller` finds Müller).
- Resizing the window collapses to two and then one pane with working back buttons.
- `contacts-cli import` into the running store makes the new contact appear within 1 s.
- `xvfb-run -a cargo test -p contacts-app` runs the smoke test and passes in CI
  (`GSK_RENDERER=cairo`).
- PR description contains screenshots of the wide, medium and narrow layouts (take them
  under Xvfb, e.g. `xvfb-run -s "-screen 0 1400x900x24" … & import -window root shot.png`).

**Tests to write.** Smoke test; unit tests for any non-trivial adapter code (e.g.
building the card's row list from a `Contact`, which should be a pure function returning
row descriptions so it is testable without a display).

---

### M6: Editing

**Goal.** Create, edit and delete contacts, like Apple Contacts' edit mode.

**Depends on.** M5.

**Scope.**

1. **Edit mode:** an "Edit" button (Ctrl+L) in the card header turns the card into
   inline editors: `AdwEntryRow`s for name parts (prefix/middle/suffix/nickname behind
   an "Add field" menu, like Apple), company, department, job title; repeating groups
   for phones, emails, URLs, addresses, dates with a label dropdown (`AdwComboRow` or a
   `GtkDropDown` in the row: the Label enum + "Custom…" which asks for text), a remove
   button per row and an "add phone/email/…" row at the end of each group; birthday with
   a date picker that allows "no year"; multi-line note (`GtkTextView`).
   "Done" saves, "Cancel" discards (with a confirm dialog if there are changes).
2. **Validation:** a contact needs at least one of name, company, phone or email; phone
   fields accept anything, but show a subtle warning icon if `match_key` yields none.
3. **Save:** through `Store::save` (atomic). Edits must keep `extra` properties untouched,
   so a contact edited in the app still round-trips Apple-only data.
4. **New contact:** "+" button (Ctrl+N) creates an empty contact with a fresh UID, opens
   it in edit mode; Cancel on a never-saved contact discards it.
5. **Delete:** Delete key or menu item, `AdwAlertDialog` confirmation ("Delete Jürgen
   Müller?"), then `gio::File::trash()` on the contact's file (recoverable from the
   desktop trash), selection moves to the neighbour.
6. **Photos:** click on the avatar in edit mode: "Choose photo…" (`gtk::FileDialog`,
   JPEG/PNG), "Remove photo". Uses `contacts_core::photo::normalize_photo`.
   Drag-and-drop of an image file onto the avatar in edit mode does the same.
7. Undo is not required; the trash covers deletes.

**Acceptance criteria.**

- Create, edit (every field type), cancel, save and delete work and survive an app restart.
- Editing a fixture contact that has Apple-only properties (`X-ABUID`, `X-ABADR`, unknown
  `X-` fields) and saving keeps those properties in the file (test on the core level).
- A custom label created in the app is written as `itemN.X-ABLabel` and shows correctly
  after re-import into a fresh store.
- `contactsd` (if running) picks up the edit, so `contacts-cli lookup --bus` (or `lookup`)
  returns the new name.
- Smoke test extended: `--smoke-test=edit` opens edit mode on the first contact and quits.
- Screenshots of edit mode in the PR.

**Tests to write.** Pure-Rust tests for the edit model: a `ContactDraft` (in
`contacts-app` or `contacts-core`) converting `Contact ⇄ draft`, applying edits, and
validation, all without GTK.

---

### M7: Import/export UI, My Card, shortcuts, ShowContact

**Goal.** Finish v1 features: get contacts in and out from the window, My Card, keyboard
shortcuts, and opening a card from the lookup service.

**Depends on.** M6 and M4.

**Scope.**

1. **Import** (Ctrl+I, menu, empty-state button): `gtk::FileDialog` for `.vcf`
   (multiple files), a dialog asking what to do with contacts that already exist
   (Replace / Skip / Keep both, default Replace), then a toast with the report
   ("312 added, 4 updated, 1 failed" with a "Details" button listing failures).
   Dropping a .vcf file onto the window does the same.
2. **Export:** "Export Selected…" and "Export All…" (`gtk::FileDialog` save, default name
   `Contacts.vcf` or `<Name>.vcf`), with a format choice "vCard 3.0 (Apple Contacts)"
   (default) / "vCard 4.0". The list allows multi-selection (Ctrl/Shift click) for this.
3. **Drag out:** dragging a list row (or the card's avatar) provides a `.vcf` file
   (`gdk::ContentProvider` with a `gio::File` in a temp dir named `<Name>.vcf`) so it can be
   dropped into Nemo, Thunderbird, etc.
4. **My Card:** menu "Make This My Card" / "Go to My Card", stored as `me_uid` in config;
   shown with the "me" tag in the list (M5) and a "My Card" label on the card.
5. **Shortcuts** via `GtkShortcutController`/application accels, plus a
   `GtkShortcutsWindow` (Ctrl+?): Ctrl+N new, Ctrl+F search, Ctrl+L edit, Delete remove,
   Ctrl+I import, Ctrl+E export selected, Ctrl+W/Ctrl+Q close/quit, Escape cancels edit or clears search.
6. **ShowContact:** `--show-contact <UID>` (from `contactsd.ShowContact`, M4) presents the
   window and selects that contact, in the running instance if there is one; unknown UID
   shows a toast "Contact not found".
7. **Preferences** (`AdwPreferencesDialog`, available since libadwaita 1.5):
   sort order, display order, default country code (dropdown with "Germany (+49)" and a few
   neighbours, plus free entry). Saved to `config.toml`; the daemon picks up the country
   code on its next reload (document that it re-reads config on reload).
8. **About** dialog (`AdwAboutDialog`, 1.5).

**Acceptance criteria.**

- Importing `apple-export.vcf` from the empty state fills the list and shows the toast.
- Export → re-import into an empty store yields the same contacts (checked by an
  automated test of the export function, plus a manual check in the PR).
- Dragging a contact to a file manager creates a valid .vcf (manual, describe in PR).
- `busctl --user call … ShowContact s <uid>` with `contactsd` running opens the window on
  that card, both when the app is closed and when it's already open.
- All shortcuts listed work and appear in the shortcuts window.
- Smoke tests still pass; screenshots of import dialog, toast, and preferences in the PR.

**Tests to write.** Unit tests for import-report formatting and export file naming;
an integration test (under `dbus-run-session` + `xvfb-run`) that calls `ShowContact` and
checks that the app process was launched with the right argument (use
`CONTACTS_APP_BIN` pointing to a stub script that records its arguments).

---

### M8: Packaging (.deb) and release

**Goal.** One `.deb` that installs everything on Linux Mint 22.x, built reproducibly in
Docker like FritzMonitor's release, plus a GitHub Actions workflow that attaches it to a release.

**Depends on.** M7 (and therefore all earlier milestones).

**Scope.**

1. **Data files** in `data/`:
   - `io.github.juergen74.Contacts.App.desktop` (Name "Contacts", German "Kontakte",
     `Categories=Office;ContactManagement;`, `MimeType=text/vcard;text/x-vcard;`,
     `Exec=contacts %F`; opening a .vcf imports it, so add file-argument handling to the app).
   - App icon: scalable SVG + symbolic SVG in hicolor (an original simple design: person
     silhouette on a rounded square; do not copy Apple's icon).
   - `io.github.juergen74.Contacts.App.metainfo.xml` (AppStream, passes `appstreamcli validate --no-net`).
   - D-Bus activation file and systemd user unit from M4.
2. **German translation:** extract strings with `xgettext`, add `po/de.po` with complete
   German translations (Kontakte, Bearbeiten, Fertig, Mobil, Privat, Arbeit, …; follow
   Apple's German Contacts wording), compile `.mo` at build time, install to
   `/usr/share/locale/de/LC_MESSAGES/contacts.mo`. The app picks German automatically when
   `LANG=de_DE.UTF-8`.
3. **Build:** `cargo-deb` metadata in `crates/contacts-app/Cargo.toml` (or a small
   `packaging/build-deb.sh` with `dpkg-deb` if cargo-deb can't express the multi-binary
   layout). Package name `contacts-linux` (avoid clashing with GNOME's `gnome-contacts`),
   installs `/usr/bin/contacts`, `/usr/bin/contactsd`, `/usr/bin/contacts-cli`,
   `/usr/share/dbus-1/services/…`, `/usr/lib/systemd/user/contactsd.service`, desktop file,
   icons, metainfo, locale. Depends: `libgtk-4-1 (>= 4.14)`, `libadwaita-1-0 (>= 1.5)`.
   `postinst` does nothing user-specific (D-Bus activation starts the daemon on first use;
   document `systemctl --user enable --now contactsd` for always-on).
4. **Docker build:** `packaging/Dockerfile` from `ubuntu:24.04` with the apt deps and
   rustup stable, and `packaging/build-release.sh` (Docker or Podman, same style as
   FritzMonitor's `debian/build-release.sh`) that runs the tests and writes
   `dist/contacts-linux_<version>_amd64.deb`.
5. **CI release:** `.github/workflows/release.yml`, on tag `v*` and manual dispatch, runs the
   build script and uploads the .deb as an artifact and to the GitHub release.
6. **README.md** at the repo root: what it is, screenshots, install the .deb, import from
   Apple Contacts (File → Export → Export vCard… on the Mac, then Ctrl+I), CLI and D-Bus
   usage (link `docs/DBUS_API.md`), build from source, and a note that the FritzMonitor
   integration is a planned follow-up.
7. Version `0.1.0` across the workspace; `CHANGELOG.md`.

**Acceptance criteria.**

- `packaging/build-release.sh` produces a .deb in a clean checkout.
- In a fresh `ubuntu:24.04` container: `apt install ./contacts-linux_*.deb` succeeds,
  `contacts-cli --version` runs, and under `dbus-run-session` a `busctl --user call …
  LookupNumber` D-Bus-activates `contactsd` and answers (with a store prepared via `contacts-cli import`).
  Automate this as a script `packaging/test-install.sh` and run it in the release workflow.
- `lintian` shows no errors (warnings listed in the notes file).
- `desktop-file-validate` and `appstreamcli validate --no-net` pass.
- With `LANG=de_DE.UTF-8` the smoke test runs and the window title is "Kontakte".

**Tests to write.** The install test script above; a CI check that every msgid in the
template has a German translation (`msgfmt --statistics` shows no untranslated strings).

---

### Later (not scheduled tonight)

These are THE_PLAN.md's v2 items and the postponed FritzMonitor work. Each becomes its
own plan when Jonny wants it.

- **FritzMonitor integration** (old M2, needs Jonny's OK to change FritzMonitor):
  `LinuxContactsSource` that calls `GetAllNumbers` at start and on `ContactsChanged`,
  falling back to the imported .vcf. Contract: `docs/DBUS_API.md`. Until then, FritzMonitor
  users can keep using its .vcf import, fed by `contacts-cli export --v3 -o contacts.vcf`.
- CardDAV sync with iCloud/Nextcloud (or vdirsyncer on the same folder).
- Lists (groups): planned in Part D (M11, M12). Smart lists (saved searches) stay later.
- Find duplicates and merge (by phone key and folded name).
- Birthday reminders.
- Flatpak.
- FRITZ!Box phone book via TR-064 (open question C.1).

---

## Part C: Open questions for review (none block tonight's work)

Each has a default that the milestones use until Jonny decides otherwise.

1. **FRITZ!Box phone book over TR-064?** Default: not in v1; listed under "Later".
2. **App ID.** The lookup service keeps `io.github.juergen74.Contacts` (as in THE_PLAN.md,
   it's the API FritzMonitor will use). The GTK app can't own the same bus name while the
   daemon does, so the window uses `io.github.juergen74.Contacts.App`. OK? The repo question
   from THE_PLAN.md is settled: the code lives in `Juergen74/Contacts`.
3. **Default region Germany (+49)?** Default: yes, changeable in Preferences (M7) and
   `config.toml`.
4. **UI language.** Default: English source strings with a full German translation in M8,
   chosen by the system language. Should German be the only language instead?
5. **Package name.** Default `contacts-linux`, binary `contacts`. Mint has no package
   called `contacts`, but GNOME Contacts installs `gnome-contacts`; a shorter or nicer name?
6. **Import conflicts.** Default: re-importing an Apple export *replaces* contacts with the
   same UID (so updates from the Mac win over edits made on Linux). Acceptable until CardDAV?
7. **Storage format.** Files are written as vCard 4.0; export defaults to 3.0 because Apple
   Contacts imports 3.0 most reliably. OK?
8. **Real-data check.** CI only uses synthetic data. Jonny should run the M1–M4 acceptance
   checks once on his real Apple export (`contacts-cli import Contacts.vcf`, then
   `contacts-cli lookup <a known number>`), and report any card that fails to import.
9. **Sorting.** Default sorts by family name like Apple's default, displays "Given Family".
   Same as your Mac settings?

---

## Part D: Round 2 (M9–M12): lists, delete and settings

Dec 21, 2026 · from Jonny's review of M1–M8; approved with all defaults on Dec 21
([plan document](https://claude.ai/artifact/12R35FeLo5Z8B4gcztQhRi)).

Same rules as Part A: one thread and one PR per milestone, CI green before merging,
each milestone writes `docs/milestones/MN.md` with what it built and its open
questions. FritzMonitor stays untouched, and nothing is released in this round.

Order: **M9** first; then **M10** and **M11** in parallel; then **M12**.

| Milestone | What you get | Size | Depends on |
| --- | --- | --- | --- |
| M9 Review fixes and settings | MIT license, maintainer address, Delete button in the edit form, sidebar toggle, maps setting, contactsd reloads on country code change, two lookup fixes | small | – |
| M10 Delete several contacts | "Delete…" next to "Export…", Delete key for a multi-selection, Undo toast | small | M9 |
| M11 Lists: data and service | lists stored as group cards, core + CLI + daemon support, tests | medium | M9 |
| M12 Lists: sidebar UI | create, rename, delete lists, add by drag and drop, remove from list, counts | medium–large | M10, M11 |

### Decisions (Dec 21, 2026)

1. **List storage:** one group card per list (a `.vcf` file in the store with
   `KIND:group` and `MEMBER:urn:uuid:…`), like Apple and iCloud. Not `CATEGORIES`.
2. A contact can be in **several lists**.
3. The **Delete key inside a list** asks "Remove from List" (default) or "Delete Contacts".
4. **Undo for deletes:** yes, via a hidden `.trash/` folder in the store, emptied at the
   next start.
5. Existing **`CATEGORIES`** on imported cards are kept in the file but not turned into lists.
6. **Sidebar shortcut:** F9.
7. **"(0)" after any country code** is dropped in phone match keys (not only after the
   own country code).
8. **contactsd recovers by itself** when the store folder is replaced.
9. License **MIT**; maintainer `Juergen74 <j.mueller6@gmx.net>`; German UI uses "du";
   package name `contacts-linux` stays (check again before the first release).

### M9: Review fixes and settings

1. MIT `LICENSE`, crate license fields, new `packaging/copyright`, maintainer address.
2. "Delete Contact" button at the bottom of the edit form (hidden for a new, unsaved contact).
3. Sidebar toggle: `AdwOverlaySplitView`, header bar button, F9, remembered in the window
   state; listed in the shortcuts window.
4. Maps setting in Preferences + `map_provider` in `config.toml` (default
   `openstreetmap`, or `google`); the card's address button uses it. Google uses its
   documented search link `https://www.google.com/maps/search/?api=1&query=…`.
5. contactsd watches `config.toml` (its folder, because the app saves it by atomic
   rename). Test: change the country code in the file, `LookupNumber` answers with the
   new code and `ContactsChanged` fires. Drop "(0)" after any country code (test:
   `+43 (0)1 234` matches `0043 1 234`). contactsd re-attaches its watcher when the store
   folder is deleted and recreated (test: replace the folder, lookups show the new
   contacts without a restart).
6. German strings for everything new; smoke screenshots for the edit form and preferences.

**Done when:** CI green, the .deb from the Actions run installs in a fresh container
with the new license and maintainer, screenshots show the button, toggle and setting.

### M10: Delete several contacts

1. Store: `delete_many` that moves files into `.trash/` and `restore` that moves them
   back; startup empties `.trash/`.
2. "Delete…" button on the "N Contacts Selected" page; `win.delete` works for 1 or many;
   dialog text "Delete N contacts?" (a single contact keeps "Delete Name?").
3. The Delete key opens the dialog for the current selection (list or card focused).
4. Toast "N contacts deleted" with Undo; if My Card is among them, it's cleared (and
   restored on Undo).
5. Tests: core tests for trash/restore, a smoke test that deletes 3 of 5 and undoes it.

**Done when:** deleting 5 selected contacts removes them from the list and from
contactsd lookups, and Undo brings all 5 back.

### M11: Lists: data and service

1. Model: a `Group` (list) type: UID, name, member UIDs. Stored as its own `.vcf` file in
   the store, vCard 4.0 `KIND:group` + `MEMBER:urn:uuid:…`; Apple's
   `X-ADDRESSBOOKSERVER-KIND:group` / `X-ADDRESSBOOKSERVER-MEMBER` is read too and
   written in 3.0 exports.
2. Store: load lists separately from contacts; create, rename, delete a list; add and
   remove members; members that no longer exist are skipped (and dropped on the next
   save), so M10's delete needs no list code.
3. A contact's file stays untouched when it is added to a list.
4. contactsd ignores list cards for lookups, counts and search (`GetAllNumbers` unchanged).
5. CLI: `contacts-cli lists`, `list --in "Family"`,
   `lists add/remove/create/rename/delete`; `export --list "Family"`.
6. Tests: round trip of a list file, Apple 3.0 group card import, contactsd ignores
   lists, missing members.

**Done when:** a list made with the CLI survives a contactsd reload and an export/import
round trip, and lookups are unchanged.

### M12: Lists: sidebar UI

1. The sidebar shows "All Contacts" and then each list (alphabetical) with its count;
   selecting a list filters the contact list and the search.
2. "+" button at the bottom of the sidebar and "New List" (Ctrl+Shift+N): a new row
   "Untitled List" in rename mode.
3. Rename (double-click or right-click → Rename), delete (right-click → Delete List; the
   contacts stay).
4. Add to a list: drag one or several contacts onto a list in the sidebar, or
   right-click → "Add to List" submenu.
5. Inside a list: right-click → "Remove from List"; the Delete key asks "Remove from
   List" (default) or "Delete Contacts".
6. A new contact created while a list is selected goes into that list (like the Mac).
7. Import dialog: optional "Add imported contacts to a new list" (name from the file), so
   Mac lists can be brought over list by list.
8. Export of a list from the sidebar's right-click menu.
9. German strings, smoke screenshots, a UI test that creates a list, drags 2 contacts in
   and removes one.

**Done when:** a Mac list can be rebuilt on Linux in under a minute, and the list is
still there after an app and contactsd restart.

### Out of scope for this round

FritzMonitor (including calling through the FRITZ!Box SIP account), smart lists (saved
searches), CardDAV sync, and publishing a release.
