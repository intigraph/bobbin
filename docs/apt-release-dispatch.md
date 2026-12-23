# Signed apt repository dispatch

After a release is published, the **Notify signed apt repository** job in
`.github/workflows/release.yml` sends a `release-published` repository dispatch
to `scbrown/apt`, whose publisher then repackages the release. The job waits
for the **Create release** job, which is the one that takes the draft release
public, so the apt publisher never sees a release without its assets.

The job uses the repository secret `APT_DISPATCH_TOKEN`: a fine-grained token
restricted to `scbrown/apt` with Contents write access. A person must set it.
Without the secret, the job warns, skips the dispatch and succeeds. The
scheduled publish in `scbrown/apt` then picks up the release, later than a
dispatch would. When the secret is set, the job fails if the request cannot be
sent or GitHub answers anything other than 204.

Correct the credential or network problem, then rerun that job alone. It
rebuilds and republishes nothing:

```sh
gh run rerun <release-run-id> --job <notify-apt job id>
```

Confirm delivery in the apt publisher runs: a `repository_dispatch` run should
appear shortly after the release. `scripts/test-apt-dispatch.py` exercises the
step offline with `curl` replaced by a shell function.
