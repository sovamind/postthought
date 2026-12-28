# Mail Sort

Tags and files mail in Outlook (Microsoft 365, through Microsoft Graph) and Gmail
(through the Gmail API). For Windows and Linux. There is no Mac version; see FAQ.md.

It never deletes mail. **Test** changes nothing and writes reports of what **Run** would do.

## What Run does

- **Tag:** adds Outlook categories or Gmail labels, using `mailsort.json`.
- **Sort:** files mail into `Processed/2020s/2026/Q4` (by date), sign-in codes into
  `Codes`, and repeat copies into `Processed/Duplicates`. In Gmail these are labels,
  and filed mail leaves the inbox.
- Drafts are left alone. Trash, junk and outbox are skipped unless chosen.

## First use

The program opens on **Setup**, a short interview: your addresses, the categories to use
(including your own), and what to file apart. Your answers are saved in `mailsort.json`
beside the program. For the first bulk pass, choose **All mail**; in Outlook that
includes Sent.

Each service needs an app registration of your own. The console wording below has not
been checked against the current screens.

**Microsoft** (Entra admin center, App registrations, New registration)
1. Under Authentication, add the "Mobile and desktop applications" platform with the
   redirect address `http://localhost`.
2. Under API permissions, add the delegated permission `Mail.ReadWrite`.
3. Copy the Application (client) ID into Settings. Enter your tenant ID if the
   registration is for one organization only.

**Google** (Google Cloud console)
1. Enable the Gmail API.
2. Set up the consent screen and add your address as a test user.
3. Create an OAuth client ID of type "Desktop app"; copy the ID and secret into Settings.

While the Google app is in "Testing", Google ends the sign-in after 7 days. Offering it
to other people needs Google's review of the `gmail.modify` permission.

Then: Sign in, choose a folder, set a small change limit, press **Test**, read the
changes report, and press **Run**.

## Files

`mailsort.json` holds your accounts and rules, and no secrets. It sits beside the program,
or in your config folder when that one cannot be written to; the last saved copy is kept
as `mailsort.bak`. `settings.toml`, in the config folder, holds the client IDs and the
Google client secret as plain text. Sign-in tokens are kept in the system keychain.

## Claude skill

**Export Claude skill** saves `mail-sort.zip`: instructions plus a copy of your rules, so
Claude can tag and file new mail the same way. Add it in Claude under Customize, Skills
(claude.ai/customize/skills). It has not been tried with a live Claude account, and what
it can change depends on the mail connector. Export again after changing your rules; the
copy inside the skill does not update itself. The zip holds your addresses.

## Linux

The Linux build was made on Ubuntu 24.04 and needs that release or newer. It needs
`libxkbcommon-x11` and a keychain service (GNOME Keyring or KWallet).

## Building from source

Each package holds the full source in `source/`, so you can read it and build your own
copy instead of running the one supplied. Run `build.ps1` (Windows, in PowerShell) or
`build.sh` (Linux). Both run the tests first and use the exact library versions in
`Cargo.lock`. The libraries are downloaded from crates.io and are not in the package.
`build.ps1` has not been run on Windows. If PowerShell blocks it, run
`cargo build --release --locked` in the same folder.

The supplied Windows program was cross-built on Linux with
`cargo build --release --target x86_64-pc-windows-gnu`, so your own build will not be
byte for byte the same.

## Credits

The window is built with Slint, under its royalty-free license, which asks for the
credit shown on the About tab. No license has been chosen for Mail Sort itself yet.
