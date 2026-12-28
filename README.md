# Mail Sort

Tags and files mail in Outlook (Microsoft 365, through Microsoft Graph) and Gmail
(through the Gmail API). For Windows and Linux. There is no Mac version; see FAQ.md.

It never deletes mail. **Test** changes nothing and writes reports of what **Run** would do.

## What Run does

- **Tag:** adds Outlook categories or Gmail labels, using `rules.toml` and `accounts.txt`.
- **Sort:** files mail into `Processed/2020s/2026/Q4` (by date), sign-in codes into
  `Codes`, and repeat copies into `Processed/Duplicates`. In Gmail these are labels,
  and filed mail leaves the inbox.
- Drafts are left alone. Trash, junk and outbox are skipped unless chosen.

## First use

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

The "Open rules and accounts folder" button shows `rules.toml`, `accounts.txt` and
`settings.toml`. Sign-in tokens are kept in the system keychain, not in these files.
`settings.toml` holds the Google client secret as plain text.

The Linux build was made on Ubuntu 24.04 and needs that release or newer. It needs
`libxkbcommon-x11` and a keychain service (GNOME Keyring or KWallet).

## Building

    cargo test
    cargo build --release
    cargo build --release --target x86_64-pc-windows-gnu   # Windows, from Linux

## Credits

The window is built with Slint, under its royalty-free license, which asks for the
credit shown on the About tab. No license has been chosen for Mail Sort itself yet.
