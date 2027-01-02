# Releasing

Decisions: D-362 (updater), D-364 (packages), D-365 (version and build), D-366
(release workflows), D-593 (kind of key), D-716 (the iPhone).

## Once, before the first release

These need @J3vb: they make or hold a secret, or cannot be undone.

1. Make the signing key on a PC that is not a build machine, with a password:
   `minisign -G -p owncord-native.pub -s owncord-native.key`. Use minisign 2 or
   later, in a folder outside every repository. Keep a copy of the key and the
   password offline, in two places. When both are lost, installed apps can never
   be updated again.
2. In the repository settings, make an environment `release` with @J3vb as
   required reviewer, for the tags `v*` and the branch `main` only. Give it two
   secrets: `OWNCORD_SIGNING_KEY` (the whole key file) and
   `OWNCORD_SIGNING_PASSWORD`.
   The limit to those tags and that branch matters: it is what keeps a workflow
   on another branch away from the key.
3. Make the pre-release that the installed apps read:
   `gh release create updates-stable --prerelease --latest=false --target main
   --title "Update channel" --notes "The file the installed apps read. Not a
   release."` Keep the repository setting for immutable releases off, because
   this one gets a new file with each offer.
4. Add a tag rule: only @J3vb can make, move or delete `v*` and
   `updates-stable`.
5. Put the public key (the second line of the `.pub` file) in `RELEASE_KEYS` in
   `crates/owncord-client/src/updater/keys.rs`, as an ordinary PR. From then on a
   build looks for updates.

The Windows installer has no Authenticode signature yet, so Windows warns when it
is started for the first time. Updates are not affected.

## Each release

1. A PR to `main` with the new `version` in `Cargo.toml` and a section
   `## v1.2.0` in `CHANGELOG.md`. The draft shows that section, and so does the
   app once the version is offered (D-712).
2. On that commit of `main`, run the workflows Perf, Voice interop, Nightly and
   Fuzz by hand, without changing their inputs, and wait until all pass. CI ran there by
   itself; when a later commit cancelled that run, use "Re-run all jobs" on it.
3. Tag the commit: `git tag -s v1.2.0 && git push origin v1.2.0`. The workflow
   Release checks the tag, builds and tries the packages, and waits for approval
   to sign. The hashes of the packages are on the run's page; the Sign job prints
   them again, and they must be the same. It ends with a draft release. When a
   job had to run again there can be two drafts: delete the older one.
4. Read the draft, install a package from it, and publish it. Nobody is told yet.
   `OwnCord-1.2.0-unsigned.ipa` is for the iPhone. Put it on one as
   `packaging/ios/README.md` says: the simulator of the workflow has no
   microphone, no lock screen and no Bluetooth.
   The draft waits for the iPhone job too; run that one again when the simulator
   did not start.
5. Run the workflow "Offer an update" for that version, at first for 10 percent.
   Read the offer on the run's page before you approve the signing. Run it again
   with more when no problem shows, up to 100.

## Afterwards

- **Stop a release:** run "Offer an update" with 0 percent. Who has not updated
  yet is not told any more; "Check for updates" still finds it.
- **Go back:** the app never goes to an older version by itself. Bring out the old
  code under a higher number. By hand an older installer can be run over a newer
  app; settings the old version does not know stay as they are.
- **Renew:** an offer holds 180 days. Without a newer one by then the apps say
  that they could not find out what is newest. Run "Offer an update" for the
  same version again, with the percentage it had: the form starts at 10.
- **Change the key:** a release signed with the old key carries both public keys,
  and only the release after it is signed with the new one. An app from before
  that release knows only the old key, so it takes nothing any more once offers
  are signed with the new one and must be updated by hand. Keep the release with
  both keys on offer for months first.
