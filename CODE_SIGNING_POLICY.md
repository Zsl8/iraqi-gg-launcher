# Code signing policy

Windows installers of this launcher are built from this repository by GitHub Actions
(`.github/workflows/build.yml`) and code-signed there through SignPath.

> Status: applied for free code signing for open source projects from the SignPath Foundation.
> Until the project is approved, builds are not code-signed.
> Once approved: *Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).*

## What gets signed

Only installers built by the workflow in this repository, from the code in this repository, are signed. Nothing built
on a personal computer and nothing from another project is signed with this certificate.

## Team roles

| Role | Members |
|---|---|
| Committers and reviewers | [Zsl8](https://github.com/Zsl8) |
| Approvers (approve each signing request) | [Zsl8](https://github.com/Zsl8) |

All members use multi-factor authentication on GitHub and SignPath.

## Privacy

The launcher talks only to the game store server it was built for (for the official builds, `api.iraqi.gg` and
`cdn.iraqi.gg`), and only to do what the player asks for:

- **Signing in:** the username and password the player types, the name of the PC, and an anonymous PC identifier
  (a one-way hash of the motherboard's hardware ids) so an account works on one PC only.
- **Using the launcher:** the list of games the account has, game downloads and updates, and launcher updates.

It sends no other personal data, no usage tracking and no analytics, and it talks to no other servers, except that
the installer may download Microsoft's WebView2 runtime from Microsoft when it is missing.
