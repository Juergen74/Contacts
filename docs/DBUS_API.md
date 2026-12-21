# contactsd D-Bus API

Dec 2026 · API version 1 · implemented in `crates/contactsd` (M4)

`contactsd` is a small user service that turns phone numbers into contact names. It
holds every contact of the store (`~/.local/share/contacts/`) and a number → names
index in memory, watches the store folder, and tells clients when something changed.
This document is the contract for clients such as FritzMonitor.

## Names

| What | Value |
| --- | --- |
| Bus | session bus |
| Bus name | `io.github.juergen74.Contacts` |
| Object path | `/io/github/juergen74/Contacts` |
| Interface | `io.github.juergen74.Contacts1` |
| Errors | `io.github.juergen74.Contacts1.Error.NotFound`, `io.github.juergen74.Contacts1.Error.Failed` |

A D-Bus activation file (`data/io.github.juergen74.Contacts.service`, installed by the
package) starts the service on the first call, through the systemd user unit
`contactsd.service` when systemd is there. Once running, it stays up (no idle exit), so
every later call is answered from memory.

## Members

| Member | Signature | Description |
| --- | --- | --- |
| `GetAllNumbers()` | → `a{sas}` | Every match key (see below) with the names of all contacts that have that number, in contact order. Contacts without a lookup name are left out. This is what a client caches. |
| `LookupNumber(number)` | `s` → `as` | Names for one number as the phone shows it. Empty array if unknown or not a number (`**610`, `anonymous`, empty); never an error. |
| `LookupNumberDetailed(number)` | `s` → `aa{sv}` | One dictionary per match, same order as `LookupNumber`, see below. |
| `Search(query, limit)` | `su` → `aa{sv}` | Contacts matching a search query, like the search field of the app, sorted like the app's list. `limit` 0 means 50. |
| `ShowContact(uid)` | `s` → () | Opens the contact in the Contacts window (`contacts --show-contact <uid>`). `Error.NotFound` if no contact has that UID, `Error.Failed` if the window can't be started. |
| `ContactsChanged` | signal `t` | Sent after every reload that changed a contact or the index, with the new generation. |
| `Version` | property `u`, constant | `1`. A future incompatible API gets a new interface name (`Contacts2`). |
| `Generation` | property `t` | Starts at 1 when the service starts, +1 per change. Emits `org.freedesktop.DBus.Properties.PropertiesChanged`. |

Dictionary keys of `LookupNumberDetailed` (all values are strings, `s`):

| Key | Value |
| --- | --- |
| `uid` | contact UID |
| `name` | the lookup name (same as `LookupNumber`) |
| `organization` | company, may be empty |
| `label` | label of the matching number: `mobile`, `iphone`, `home`, `work`, `main`, `home_fax`, `work_fax`, `pager`, `other`, or the custom label text |
| `photo_path` | absolute path of the contact photo in `~/.cache/contacts/photos/` (mode 600), or empty if the contact has no photo. Written when first asked for. |

Dictionary keys of `Search`: `uid` `s`, `name` `s` (display name), `organization` `s`,
`phones` `as` (numbers as written on the card), `emails` `as`.

## Matching rules

Numbers are compared by a *match key*, a port of FritzMonitor's
`PhoneNumber::germanMatchKey` with the country code from `config.toml`
(`default_country_code`, default `49`):

1. Strip a leading `tel:`, spaces, tabs, `-`, `.` and `/`.
2. Drop a trunk `(0)` written right after a country code of one to three digits:
   `+49 (0)30 …`, `0049 (0)30 …`, `+43 (0)1 …`. (FritzMonitor drops it only after its
   own country code; since M9 this service drops it after any country code. Numbers
   shown by the phone never contain `(0)`, so the keys stay compatible.)
3. Drop the remaining parentheses. Anything that is not a digit then (besides a
   leading `+`) means "not a number": no key, nothing found.
4. International numbers (`+…` or `00…`) become `+<digits>`.
5. National numbers with a leading `0` become `+<country code><rest>`.
6. Other numbers (local numbers without area code, like `5550123`) are kept as is and
   only match exactly.

| As written or shown | Key |
| --- | --- |
| `(030) 555-0123` | `+49305550123` |
| `+49 30 5550123`, `0049 30 5550123`, `+49 (0)30 5550123` | `+49305550123` |
| `0043 30 5550123` | `+43305550123` |
| `+43 (0)1 234`, `0043 1 234` | `+431234` |
| `5550123` | `5550123` |
| `**610`, `anonymous`, `00`, empty | none |

A number shared by several contacts (a family landline) returns every name, in
*contact order*: the order of the files in the store, which is import order for
contacts created by the app or CLI. A name is listed once per number.
`contacts-core::join_names` shows such a list the way FritzMonitor does
(`"A / B / C +2"`).

The lookup name is the card's `FN`, else "Given Family" from `N`, else the company
(same rules as FritzMonitor's vCard import).

## Examples

```sh
busctl --user call io.github.juergen74.Contacts /io/github/juergen74/Contacts \
    io.github.juergen74.Contacts1 LookupNumber s "030 555-0100"
# as 2 "Jürgen Müller" "Anna Müller"

busctl --user call io.github.juergen74.Contacts /io/github/juergen74/Contacts \
    io.github.juergen74.Contacts1 LookupNumberDetailed s "+49 151 5550101"

busctl --user call io.github.juergen74.Contacts /io/github/juergen74/Contacts \
    io.github.juergen74.Contacts1 Search su "müller" 10

busctl --user get-property io.github.juergen74.Contacts /io/github/juergen74/Contacts \
    io.github.juergen74.Contacts1 Generation

# Watch for changes
busctl --user monitor --match "type='signal',interface='io.github.juergen74.Contacts1'"
```

The same with `gdbus`:

```sh
gdbus call --session --dest io.github.juergen74.Contacts \
    --object-path /io/github/juergen74/Contacts \
    --method io.github.juergen74.Contacts1.GetAllNumbers

gdbus call --session --dest io.github.juergen74.Contacts \
    --object-path /io/github/juergen74/Contacts \
    --method io.github.juergen74.Contacts1.ShowContact "5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001"

gdbus monitor --session --dest io.github.juergen74.Contacts
```

## Running the service

```sh
contactsd                       # session bus, store from $CONTACTS_STORE or ~/.local/share/contacts
contactsd --store /tmp/s -v     # another store, debug logging
contactsd --replace             # take over from a running instance (which exits)
contactsd --address unix:path=/run/user/1000/bus
```

- Exits with status 1 and a clear message if the bus name is taken and `--replace`
  wasn't given.
- `SIGHUP` reloads config and contacts (`systemctl --user reload contactsd`);
  `SIGTERM`/`SIGINT` exit cleanly.
- Logging goes to stderr (the journal under systemd); `CONTACTS_LOG` takes a
  `tracing` filter such as `debug` or `contactsd=trace`.
- File changes are noticed through inotify, debounced by 250 ms; a whole reload of a
  few thousand contacts takes milliseconds. Dotfiles and `*.tmp` files are ignored
  (the app writes `.<name>.tmp` and renames it). Writing a file again with the same
  content doesn't send `ContactsChanged`.
- A broken `config.toml` is reported in the log and the previous settings are kept.
  A broken `.vcf` file is reported and skipped; the rest still loads.

## Integrating a client such as FritzMonitor

The service is built so that a caller's name is known *before* the phone rings: the
client keeps the whole table in memory and never makes a D-Bus call on the call path.

1. **At start**, call `GetAllNumbers()` and keep the `a{sas}` map. For a few thousand
   contacts this is one message of a few hundred KB, answered in a few milliseconds.
   Remember the `Generation` if you want to detect missed signals.
2. **On an incoming call**, compute the match key of the caller's number with the same
   rules (FritzMonitor already has `PhoneNumber::germanMatchKey`) and look it up in the
   map. Join several names with `CallPresentation::joinContactNames`.
3. **Subscribe to `ContactsChanged`** (match rule
   `type='signal',sender='io.github.juergen74.Contacts',interface='io.github.juergen74.Contacts1',member='ContactsChanged'`)
   and call `GetAllNumbers()` again when it arrives. Do the refetch off the call path
   and swap the map in one step.
4. **Fall back if the service is missing.** If `GetAllNumbers` fails with
   `org.freedesktop.DBus.Error.ServiceUnknown` (not installed) or the name has no owner,
   keep using the existing source (FritzMonitor's imported `.vcf` copy). Watch
   `NameOwnerChanged` for `io.github.juergen74.Contacts`: when it gets an owner again
   (service restarted or installed), refetch.
5. **Optional:** `LookupNumberDetailed` gives the label ("mobile", "home") and a photo
   path for a richer notification; `ShowContact(uid)` opens the contact in the window,
   for example from a notification button.

With libdbus-1 (what FritzMonitor's Linux build links), step 1 is a
`dbus_message_new_method_call("io.github.juergen74.Contacts", "/io/github/juergen74/Contacts", "io.github.juergen74.Contacts1", "GetAllNumbers")`
and iterating the reply's array of dict entries (`DBUS_TYPE_DICT_ENTRY` of string and
array of string). A Qt client can use `QDBusInterface` with
`QMap<QString, QStringList>` registered as a meta type.

The API never changes incompatibly under the name `Contacts1`; new methods or
dictionary keys may be added, so clients should ignore keys they don't know.
