# Security policy

## Reporting a vulnerability

Please do not open a public issue for a security problem.

Report it privately through GitHub: open the repository's **Security** tab
and choose **Report a vulnerability**. You will get a reply within seven
days. If the report is confirmed, we will agree a disclosure date with you,
fix the problem, and credit you in the release notes unless you prefer
otherwise.

## What counts

- A plugin escaping its sandbox, or using a permission it was not granted
- A crafted link (`azmusic://`, `youtubemusic://`), theme file, plugin
  manifest or server response that makes azmusic run code, read or write
  files it should not, or leak the sign-in cookies
- Sign-in credentials being logged, stored unprotected, or sent anywhere
  other than the service they belong to

## Supported versions

Only the latest release receives security fixes. Before 1.0, that means the
latest pre-release.

## Dependencies

`cargo deny` checks every dependency against the RustSec advisory database
on each pull request and each push to `main`. Nothing runs it on a
schedule, so an advisory published while `main` is quiet is seen at the next
push.
