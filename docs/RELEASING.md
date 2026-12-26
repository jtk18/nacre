# Releasing nacre

Pushing a `v*` tag runs [release.yml](../.github/workflows/release.yml), which:

1. checks that the tag matches `Cargo.toml` and is on `main`;
2. builds static binaries for x86-64 and arm64, and tests them;
3. makes the `.deb` and `.rpm` packages, and signs the `.rpm`s;
4. builds the apt and yum repositories from them and the packages of the four
   releases before, and signs the indexes;
5. installs nacre from those repositories on every supported distribution;
6. publishes the GitHub release, then the repositories, at
   <https://jtk18.github.io/nacre>;
7. installs nacre from there.

Nothing is public until step 6. Pull requests that touch the packaging run
steps 1 to 5 with a throwaway key, and so does starting the workflow by hand.

## To release

1. Set `version` in `Cargo.toml`, run `cargo check` to update `Cargo.lock`,
   and commit both to `main`.
2. Wait for CI, then `git tag v0.1.0 && git push origin v0.1.0`.

Pre-releases (`v0.2.0-rc1`) are refused.

## crates.io

The package is `nacre-perl-cover`, because `nacre` there is an unrelated crate.
The command and the library are still `nacre`. The workflow doesn't publish to
crates.io: after the release, run `cargo publish --dry-run`, then
`cargo publish`, from a clean checkout of the tag. A published version can be
yanked but not replaced.

## Setting up, once

**The signing key.** Everyone who adds the repository trusts it. Make it on a
machine you trust, and use it for nothing else:

```sh
export GNUPGHOME=$(mktemp -d)
gpg --quick-gen-key 'nacre packages (https://github.com/jtk18/nacre)' rsa4096 sign never
gpg --armor --export-secret-keys >nacre-signing-key.asc
```

Leave the passphrase empty: the workflow has nobody to type it. Use RSA,
because RHEL 8's rpm doesn't know Ed25519. Keep `nacre-signing-key.asc` and
the revocation certificate (in `$GNUPGHOME/openpgp-revocs.d`) somewhere safe
and offline, then delete the rest. Replacing a lost key means every user has
to fetch the new one by hand.

**The `release` environment.** In the repository's Settings → Environments:

- Create `release`. Under "Deployment branches and tags" allow only the tag
  pattern `v*`, and consider requiring your own approval.
- Give it the key, as an environment secret:
  `gh secret set PACKAGE_SIGNING_KEY --env release <nacre-signing-key.asc`

**Pages.** Settings → Pages → Source: "GitHub Actions". Then in the
`github-pages` environment allow the tag pattern `v*` as well; by default it
only deploys from `main`, and step 6 would fail after the release is out.

**Tags.** A ruleset that lets only you create `v*` tags keeps anyone else with
write access from releasing.

## The files

| | |
|---|---|
| `packaging/build.sh` | builds the static binary for this machine, on Linux |
| `packaging/third-party.pl` | the licences of everything linked into it |
| `packaging/package.sh`, `nfpm.yaml` | the binary to `.deb` and `.rpm` |
| `packaging/site.sh`, `index.html` | the packages to a signed apt and yum site |
| `packaging/test-install.sh` | installs from the site in a container, and uses it |

The static build uses mimalloc. With musl's own allocator nacre is about 8
times slower, because its threads wait for each other. With mimalloc it is
faster than the ordinary glibc build.
