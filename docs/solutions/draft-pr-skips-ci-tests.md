# A draft PR shows no CI test run

**Problem:** On PR #199 (a draft), the CI `test` and `gantry` jobs were skipped. The PR had no test results, so the only check evidence was a local run.
**Cause:** `.github/workflows/test.yml` sets `if: ${{ !github.event.pull_request.draft }}` on the test job. CI runs `scripts/test.sh` only once the PR is out of draft.
**Fix:** On a draft PR, run `scripts/test.sh` locally at the head commit and record the exit code, the `All packages passed.` line and the head SHA. Any gate that needs CI's test job must wait until the PR is out of draft, and then must check that job's result at the head it reviews.
**Seen in:** #162, PR #199 (the review and verify stations both noted the skipped job).
