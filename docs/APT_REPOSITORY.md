# The Contacts APT repository

Users install `contacts-linux` from <https://juergen74.github.io/Contacts/>, a signed
APT repository served by GitHub Pages from this repository. Installing the .deb once
adds the repository to apt (`/etc/apt/sources.list.d/contacts-linux.list`, key in
`/usr/share/keyrings/contacts-linux-archive-keyring.gpg`), so later versions come
through the Update Manager, and the Software Manager lists the app like any other
package. `apt purge contacts-linux` removes the entry again; a plain remove keeps it,
and so does turning it off in Software Sources.

Why not Flathub: its [Generative AI policy](https://github.com/flathub-infra/documentation/blob/main/docs/02-for-app-authors/02-requirements.md#generative-ai-policy)
(December 2026) does not accept AI-written Flatpak manifests, and this app is mostly
written with Claude.

## Files

| File | What it does |
|------|--------------|
| `packaging/apt/repo.conf` | URL, suite (`stable`), component (`main`), file names |
| `packaging/apt/build-repo.sh` | builds the site: `pool/`, `dists/stable/` with signed `InRelease`, the public key, `contacts-linux_latest_amd64.deb` and `index.html` |
| `packaging/apt/new-signing-key.sh` | makes the signing key (once) |
| `packaging/apt/contacts-linux-archive-keyring.gpg` | public key, built into the .deb |
| `packaging/apt/postinst.in`, `postrm.in` | add the sources entry on install, remove it on purge |
| `packaging/apt/test-repo.sh` | builds the repository with a throwaway key and lets apt fetch, verify and download from it |
| `.github/workflows/apt-repository.yml` | publishes the site with the .deb of every GitHub release; runs after each `v*` tag, or by hand |

## One-time setup

1. **Make the repository public** (Settings → General → Danger Zone → Change
   visibility). Pages on a free account and release downloads for other people need it.
2. **Signing key.** The key in `packaging/apt/contacts-linux-archive-keyring.gpg` was made
   on 21 Dec 2026 on Jonny's computer (fingerprint
   `2521 B926 B8B9 85E1 0F44 0581 0474 A238 840E 5602`); its secret half is not in this
   repository. Only the `APT_SIGNING_KEY` secret below is still needed for it. To make
   a new key instead, on your own computer, in this checkout:

   ```sh
   packaging/apt/new-signing-key.sh ~/contacts-apt-signing-key.asc
   ```

   Commit `packaging/apt/contacts-linux-archive-keyring.gpg` (the public key). Copy the
   whole content of `~/contacts-apt-signing-key.asc` into a new repository secret named
   `APT_SIGNING_KEY` (Settings → Secrets and variables → Actions → New repository
   secret). Keep a backup of the file in a safe place (a password manager), then
   delete it. If the key is lost, users must install a new .deb by hand once.
3. **Pages.** Settings → Pages → Build and deployment → Source: **GitHub Actions**.
4. **Release** as described in the README (`v<version>` tag). The Release workflow
   then runs the APT repository workflow. For a release made before the setup, run
   Actions → APT repository → Run workflow.

A .deb built before step 2 contains neither the key nor the sources entry, so it does
not add the repository.

## Check

On Mint: `sudo apt update` lists `https://juergen74.github.io/Contacts stable InRelease`
without warnings, and `apt policy contacts-linux` shows the repository as the source
of the newest version.
