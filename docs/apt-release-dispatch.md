# Signed apt repository dispatch

After a release is published, the **Notify signed apt repository** job in
`.github/workflows/release.yml` sends a `release-published` repository dispatch
to `scbrown/apt`, whose publisher then repackages the release. The job waits
for the **Create release** job, which is the one that takes the draft release
public, so the apt publisher never sees a release without its assets.

The job needs the repository secret `APT_DISPATCH_TOKEN`: a fine-grained token
restricted to `scbrown/apt` with Contents write access. A person must set it.
The job fails when the secret is missing, when the request cannot be sent, or
when GitHub answers anything other than 204. That failure is deliberate: no
scheduled run on the apt side would pick up a missed release.

Correct the credential or network problem, then rerun that job alone. It
rebuilds and republishes nothing:

```sh
gh run rerun <release-run-id> --job <notify-apt job id>
```

Confirm delivery in the apt publisher runs: a `repository_dispatch` run should
appear shortly after the release. `scripts/test-apt-dispatch.py` exercises the
step offline with `curl` replaced by a shell function.
