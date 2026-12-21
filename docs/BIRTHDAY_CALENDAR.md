# Birthdays in Calendar

Contacts can show the birthdays and anniversaries of your contacts in Linux Mint's
Calendar, the way Apple Contacts does on a Mac. Contacts stays the only place where
you change them: in Calendar they are read-only.

![The birthday calendar in Preferences](images/birthday-calendar-prefs.png)

## Setting it up

1. In Contacts, open **Preferences** and switch on **Show Birthdays in Calendar**.
   Contacts shows a server URL, a user name and a password, each with a copy button.
2. In Calendar, open **Calendars**, choose **Add a New Calendar…** and then
   **CalDAV (Nextcloud, Memotoo, etc.)**.
3. Paste the three values and press **Add**. Use the server URL exactly as shown,
   with `http://`: without it Calendar tries `https://`, which the birthday
   calendar doesn't offer.

A calendar called "Contacts Birthdays" ("Geburtstage aus Kontakte" in German)
appears. The clock calendar in the Cinnamon panel shows the birthdays too, because
it reads Calendar's events.

When you add, change or delete a birthday, Contacts asks Calendar to fetch the
calendar again, so the change shows within seconds. Calendar also fetches it on its
own every 15 minutes.

## What you see

- Birthdays as "Anna Muster's Birthday" ("Geburtstag von Anna Muster"), every year
  from the year of birth on, or every year when the year is not known.
- Anniversaries (dates labelled "Anniversary" in Apple Contacts) as
  "Anna Muster's Anniversary".
- A birthday on 29 February shows on 28 February in other years.
- All-day events, marked free (they don't block your time).

## How it works

Calendar (Clockenstein, Linux Mint 27) only reads local calendars and online
calendars that speak CalDAV, the standard that Nextcloud and others use. So
`contactsd`, the Contacts background service, runs a small, read-only CalDAV
server:

- It listens on `127.0.0.1` only. That address is your own computer: no other
  computer can reach it, and nothing is sent to the internet.
- It asks for the password, so other user accounts on the same computer can't read
  it either. The password is random and stored in `~/.config/contacts/config.toml`
  (readable only by you).
- It refuses every change (HTTP 403). Edit birthdays in Contacts.
- Switching it on runs `systemctl --user enable --now contactsd.service`, so the
  service starts at every login and the calendar is there when Calendar looks.

The settings in `config.toml`:

```toml
[birthday_calendar]
enabled = true
port = 52640          # on 127.0.0.1; change it if another program uses it
password = "…"        # set by Preferences
```

`contactsd` notices changes to the file, so a new port or password applies at once.
If you change the port, change the server URL in Calendar too.

The same server can also offer your contacts to Thunderbird as an address book
(`[address_book]`, see [THUNDERBIRD.md](THUNDERBIRD.md)); it then uses this port and
password too.

Paths on the server: `/` is the principal and calendar home, `/birthdays/` the
calendar and `/birthdays/<uid>.ics` one event. A `calendar-query` with a time range
returns the single days in that range, because Calendar stores events as they come
and doesn't expand repeating events itself.

## Other calendar apps

Any CalDAV client on the same computer can use the calendar, for example GNOME
Calendar through GNOME Online Accounts, Evolution or Thunderbird. Linux Mint 22's
GNOME Calendar reads calendars from Evolution Data Server instead; add the calendar
there as a CalDAV calendar in Evolution.
