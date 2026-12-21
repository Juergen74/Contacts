# Documentation

For installing and using Contacts, start with the [README](../README.md).

## Reference

- [BIRTHDAY_CALENDAR.md](BIRTHDAY_CALENDAR.md): birthdays in Linux Mint's Calendar,
  how to set it up and how the local CalDAV calendar works.
- [DBUS_API.md](DBUS_API.md): the `contactsd` D-Bus API, the phone number matching
  rules and a guide for clients such as FritzMonitor.
- Man pages: [contacts(1)](../packaging/man/contacts.1),
  [contacts-cli(1)](../packaging/man/contacts-cli.1) and
  [contactsd(1)](../packaging/man/contactsd.1), installed with the package
  (`man contacts-cli`).

## How it was built

These are development notes, kept as a record. They describe the state at the time
they were written; where they differ from the README or DBUS_API.md, those win.

- [THE_PLAN.md](THE_PLAN.md): the original goals and architecture.
- [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md): the plan split into milestones
  M1 to M8.
- Milestone notes, with screenshots and the decisions made along the way:

| Milestone | Topic |
| --- | --- |
| [M1](milestones/M1.md) | Workspace, CI and the `vcard-lite` crate |
| [M2](milestones/M2.md) | `contacts-core`: model, phone keys, folder store, search |
| [M3](milestones/M3.md) | `contacts-cli` |
| [M4](milestones/M4.md) | `contactsd`: the D-Bus lookup service |
| [M5](milestones/M5.md) | Read-only window |
| [M6](milestones/M6.md) | Editing |
| [M7](milestones/M7.md) | Import/export UI, My Card, shortcuts, ShowContact |
| [M8](milestones/M8.md) | Packaging (.deb) and release |
| [M9](milestones/M9.md) | Review fixes and settings |
| [M10](milestones/M10.md) | Delete several contacts |
| [M11](milestones/M11.md) | Lists: data and service |
| [M12](milestones/M12.md) | Lists in the sidebar |

The call, mail and browser buttons on the card were added after M12 (pull request
#14) and have no milestone note.
