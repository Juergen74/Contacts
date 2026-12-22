# Address Book in Thunderbird

Thunderbird can use your contacts as an address book, so it suggests e-mail
addresses from Contacts while you write a mail. Contacts stays the place where you
change them: in Thunderbird the address book is read-only.

![The address book in Preferences](images/thunderbird-prefs.png)

## Setting it up

1. In Contacts, open **Preferences** and switch on **Share with Thunderbird**.
   Contacts shows a server URL, a user name and a password, each with a copy button.
2. In Thunderbird, open the **Address Book**, click the arrow next to
   **New Address Book** and choose **Add CardDAV Address Book**.
3. Enter the user name and the server URL exactly as shown, with `http://`, and
   click **Continue**. Thunderbird then asks for the password; paste it and let
   Thunderbird remember it.
4. Thunderbird lists the address books it found. Tick **Contacts** and click
   **Continue**.

The list also offers one address book per list, such as "Contacts: Family" ("Kontakte:
Family" in German). Tick them only if you want them: a person in a list is in
"Contacts" too, so with both ticked Thunderbird may suggest them twice.

If the birthday calendar is on as well, both use the same server URL, user name
and password.

## When changes show up

Thunderbird syncs when it starts and then every 30 minutes. In the address book's
**Properties** you can make that more often; each sync only asks for what changed,
so even every few minutes costs almost nothing.

## What it can and can't do

- Every contact, with all its phone numbers, e-mail addresses, addresses, birthday,
  notes and photo, as a vCard 4.0.
- Read-only: Thunderbird greys out editing. Change contacts in Contacts. (Adding and
  editing from Thunderbird is planned as a next step.)
- Thunderbird can't sync lists over CardDAV
  ([Mozilla bug 1668791](https://bugzilla.mozilla.org/show_bug.cgi?id=1668791)), so
  each list is offered as an address book of its own instead.

## How it works

`contactsd`, the Contacts background service, runs one small server for the birthday
calendar and the address books:

- It listens on `127.0.0.1` only. That address is your own computer: no other
  computer can reach it, and nothing is sent to the internet.
- It asks for the password, so other user accounts on the same computer can't read
  it either. The password is random and stored in `~/.config/contacts/config.toml`
  (readable only by you).
- It refuses every change (HTTP 403).
- Switching it on runs `systemctl --user enable --now contactsd.service`, so the
  service starts at every login.

The settings in `config.toml` (the port and password are the birthday calendar's):

```toml
[address_book]
enabled = true

[birthday_calendar]
enabled = false       # the calendar can stay off
port = 52640
password = "…"        # set by Preferences
```

Paths on the server: `/` is the principal and address book home (Thunderbird finds
it from the server URL, or from `/.well-known/carddav`), `/contacts/` holds every
contact, `/list-<id>/` the members of one list, and `<book>/<uid>.vcf` is one contact.
Each book answers `sync-collection` (RFC 6578). The change history behind the sync
tokens is kept in `~/.local/state/contacts/address-books.json` (contact IDs and
checksums, no contact data except the names of lists), so syncing goes on normally
after a restart.

A contact without a saved name is sent with the name the Contacts window shows for it:
the company, the e-mail address, the phone number or "No Name".

## If Thunderbird stops updating

Remove the address book in Thunderbird (right-click, **Delete**) and add it again as
above. This deletes only Thunderbird's copy, not your contacts. It is needed once for
an address book added with the first version of this feature, and if
`address-books.json` was deleted: Thunderbird 140 can't start over by itself with a
read-only address book.
