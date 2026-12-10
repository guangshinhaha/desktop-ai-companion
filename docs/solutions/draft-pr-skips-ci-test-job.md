# A draft PR shows no CI test result, so local test output is the only check

**Problem:** On a draft PR, `gh pr checks` shows the `test` and `gantry` jobs as skipped. A reviewer or verifier who reads only the required CI jobs sees no test result.
**Cause:** `.github/workflows/test.yml` sets `if: ${{ !github.event.pull_request.draft }}` on the `test` job, so the suite never runs while the PR is a draft.
**Fix:** On a draft PR, run `scripts/test.sh` (and `swift test` in `executor-macos`) locally at the head SHA, and record the output in the review or verify comment. Mark the PR ready for review to get the CI run before merge. Don't read a skipped job as a pass.
**Seen in:** #194, PR #202. The verify station noted that CI had not run the suite at its head. Again in #123, PR #209: CI `test` skipped at head `ecbd523` while the PR was a draft. Again in #142, PR #232: `test` and `gantry` were skipped on the draft, and the review and verify stations both noted it. Again in #89, PR #225: `test` and `gantry` skipped at head `100336c` while the PR was a draft; the verify station's local run stood in.
