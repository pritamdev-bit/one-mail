# Arch Linux packaging

Tauri has no native pacman target, so Arch users get One Mail through the
AUR or the prebuilt pacman package attached to each GitHub release. The
release also ships a `.deb`, `.rpm`, an AppImage and
`one-mail_<version>_amd64.AppImage.tar.gz` (the AppImage inside a tarball,
which preserves its executable bit).

The release workflow builds `one-mail-bin-<version>-1-x86_64.pkg.tar.zst`
in an Arch container and attaches it to the release, so installing without
the AUR is just:

```sh
sudo pacman -U one-mail-bin-<version>-1-x86_64.pkg.tar.zst
```

## The AUR package (`one-mail-bin`)

`one-mail-bin/PKGBUILD` installs the official release `.deb` payload
(binary, desktop entry, icons) as a proper Arch package.

Publishing requires an [AUR account](https://aur.archlinux.org) with an SSH
key registered. On an Arch machine:

```sh
# 1. Update pkgver in the PKGBUILD to the release version, then:
makepkg --printsrcinfo > .SRCINFO   # AUR requires this file
makepkg -si                        # local test install

# 2. Publish (first time: clone the empty repo)
git clone ssh://aur@aur.archlinux.org/one-mail-bin.git
cp PKGBUILD .SRCINFO one-mail-bin/
cd one-mail-bin && git add . && git commit -m "one-mail-bin <version>" && git push
```

For later releases just bump `pkgver`/`pkgrel`, regenerate `.SRCINFO`,
commit and push.

## Notes

- The `.deb` asset is named `One.Mail_<version>_amd64.deb` (dots, as Tauri
  normalizes the product name). Verify the exact name on the GitHub release
  page before publishing.
- The in-app auto-updater only supports AppImage installs. For pacman/AUR,
  deb, and rpm installs it shows a package-manager notice instead of
  updating, so AUR users update with their AUR helper once `pkgver` is
  bumped (keep the PKGBUILD current).
- The `-bin` package deliberately avoids building from source: OAuth client
  credentials are embedded at build time and are not public, so a
  source-built binary would have broken Gmail sign-in.
