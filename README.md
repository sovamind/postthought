# PostThought

Tags and files mail in Outlook (Microsoft 365, through Microsoft Graph) and Gmail
(through the Gmail API). For Windows and Linux. There is no Mac version; see FAQ.md.

It never deletes mail. **Test** changes nothing and writes reports of what **Run** would do.

## What Run does

- **Tag:** adds Outlook categories or Gmail labels, using `postthought.json`.
- **Sort:** files mail into `Processed/2020s/2026/Q4` (by year, quarter or month, as chosen in Setup), sign-in codes into
  `Codes`, and repeat copies into `Processed/Duplicates`. In Gmail these are labels,
  and filed mail leaves the inbox.
- Drafts are left alone. Trash, junk and outbox are skipped unless chosen.

## Upgrading from Mail Sort

PostThought was called Mail Sort before version 0.4.0. Your settings and finished setup
are copied over the first time it starts; if you kept `mailsort.json` in another folder,
put it beside the new program. Sign in again once. Remove the old `mail-sort` skill in
Claude if you added it, and export the new one.

## First use

The program opens on **Setup**, a short interview: your addresses; which categories you
need (rename any, add your own); then, one category at a time, the companies, subject
words and mailing lists that belong in it; whether date folders go by year, quarter (the
default) or month; and what to file apart. The package's `postthought.json.sample` holds
generic starting categories. Packages have no `postthought.json`, so the first run opens
the wizard. Your answers are saved in `postthought.json` beside the program. To start from
the sample instead, copy it to `postthought.json` and edit it. For the first bulk pass,
choose **All mail**; in Outlook that includes Sent.

## API access setup

Neither service lets a program read mail until it is registered. Microsoft's is built in
(see below). For Google you register your own copy once, then paste the values into PostThought's **Settings** tab. These steps follow
Microsoft's and Google's documentation as read on December 28, 2026. They have not been
clicked through with a live account, so expect small differences in wording.

### Microsoft (Outlook and Microsoft 365)

PostThought has its own app registration built in, application (client) ID
`8968a7e4-5fd4-4c5a-b598-1aff525e37e2`, so **Settings** is already filled in and you can
go straight to **Sign in**. Your organization may still have to approve the app. The
steps below are only for using your own registration instead.

You need a Microsoft Entra tenant and at least the Application Developer role in it.

1. Sign in to the Entra admin center, https://entra.microsoft.com. With more than one
   tenant, switch to the right one with the **Settings** (gear) icon at the top.
2. Go to **Entra ID > App registrations > New registration**.
   Make a new one. The **Enterprise applications** list shows other publishers' apps that
   your tenant has approved; do not use one of those.
3. Name it, for example `PostThought`.
4. Choose **Supported account types**:

   | Mailboxes you will sort | Choose | Tenant box in PostThought |
   |---|---|---|
   | Work accounts in your own organization only | Single tenant only | your tenant ID |
   | Work accounts in several organizations | Multiple Entra ID tenants | empty |
   | Work accounts and outlook.com or hotmail.com | Any Entra ID Tenant + Personal Microsoft accounts | empty |
   | outlook.com or hotmail.com only | Personal accounts only | `consumers` |

5. Select **Register**. On **Overview**, copy the **Application (client) ID**, and the
   **Directory (tenant) ID** if you chose single tenant.
6. Open **Authentication**, select **Add Redirect URI**, choose **Mobile and desktop
   applications**, enter `http://localhost` as a custom redirect URI, and **Configure**.
   Use `localhost`, not `127.0.0.1`: the program listens on a port that changes, and
   Microsoft ignores the port for `localhost`. No client secret is needed.
7. Open **API permissions > Add a permission > Microsoft Graph > Delegated
   permissions**, tick these, and select **Add permissions**: `Mail.ReadWrite`,
   `Mail.ReadWrite.Shared`, `Mail.Send`, `Mail.Send.Shared`, `MailboxSettings.ReadWrite`,
   `Contacts.ReadWrite`, `Contacts.ReadWrite.Shared`, `User.Read`, `openid`,
   `offline_access`, `email` and `profile`. None of them needs admin consent. PostThought
   does not yet send mail or use shared mailboxes or contacts; these are for planned
   features. If you signed in before this list grew, sign out and sign in again.
8. If your organization does not let users approve apps themselves, an administrator
   selects **Grant admin consent** on the same page.
9. In PostThought, **Settings**: paste the client ID, set **Tenant** as in the table, then
   **Sign in** on the Sort tab.

### Google (Gmail and Google Workspace)

1. In the Google Cloud console, https://console.cloud.google.com, create a project or
   pick one.
2. Go to **APIs & Services > Library**, open **Gmail API**, and select **Enable**.
3. Go to **Google Auth platform > Branding** and select **Get Started**. Enter an app
   name and support email, choose the audience, enter a contact email, accept Google's
   user data policy, and select **Create**.
   - **Internal:** only accounts in your own Google Workspace organization.
   - **External:** anyone else, including every gmail.com account.
4. For External, go to **Audience > Test users > Add users** and add each address you
   will sort.
5. Go to **Data Access > Add or Remove Scopes**, add
   `https://www.googleapis.com/auth/gmail.modify`, and **Save**.
6. Go to **Google Auth platform > Clients > Create Client**. Set **Application type** to
   **Desktop app**, name it, and select **Create**.
7. **Copy the client ID and the client secret now.** Google shows the full secret only
   when it is created. If you lose it, open the client and select **Add Secret**.
8. In PostThought, choose **Gmail**, paste both under **Settings**, then **Sign in** on the
   Sort tab. Google warns that the app is unverified, because it is your own
   registration and Google has not reviewed it.

**The 7-day limit.** While an External app's status is **Testing**, the sign-in expires
after 7 days and only listed test users can use it (up to 100). To stop the weekly
sign-in, go to **Audience** and select **Publish app**. It stays unverified, keeps the
warning, and is capped at 100 users for the life of the project. Offering it to more
people needs Google's verification of the `gmail.modify` scope.

Google's help center also describes a **Personal** user type with no weekly expiry,
limited to the account that created it. The developer setup guide lists only Internal
and External, so you may not see it.

### If sign-in fails

| Message | Likely cause |
|---|---|
| Microsoft: reply address or redirect URI does not match | Step 6: the URI must be `http://localhost` under Mobile and desktop applications |
| Microsoft: application is not configured as multi-tenant | Single tenant registration with the Tenant box empty |
| Microsoft: needs admin approval | Step 8 |
| Google: access blocked, app not completed verification | The address is not listed under Test users |
| Google: Gmail API has not been used or is disabled | Step 2 |

### Official documentation

- https://learn.microsoft.com/en-us/entra/identity-platform/quickstart-register-app
- https://learn.microsoft.com/en-us/entra/identity-platform/reply-url
- https://learn.microsoft.com/en-us/entra/identity-platform/quickstart-configure-app-access-web-apis
- https://developers.google.com/workspace/guides/enable-apis
- https://developers.google.com/workspace/guides/configure-oauth-consent
- https://developers.google.com/workspace/guides/create-credentials
- https://support.google.com/cloud/answer/15549945
- https://support.google.com/cloud/answer/15549257

## Using it

Sign in, choose a folder, set a small change limit, press **Test**, read the changes
report, and press **Run**.

## Files

`postthought.json` holds your accounts and rules, and no secrets. It sits beside the program,
or in your config folder when that one cannot be written to; the last saved copy is kept
as `postthought.bak`. `settings.toml` holds the client IDs and the
Google client secret as plain text. Sign-in tokens are kept in the system keychain.

Both `postthought.json` and `settings.toml` are read from beside the program first, then
from the config folder (`%APPDATA%\TekSolutions\PostThought\config` on Windows), and are
saved back where they were read from. To keep a copy of PostThought self-contained, copy
both files beside it. `settings.toml` holds the Google client secret if you entered one,
so mind where that folder is synced or shared.

## Claude skill

**Export Claude skill** saves `post-thought.zip`: instructions plus a copy of your rules, so
Claude can tag and file new mail the same way. Add it in Claude under Customize, Skills
(claude.ai/customize/skills). It has not been tried with a live Claude account, and what
it can change depends on the mail connector. Export again after changing your rules; the
copy inside the skill does not update itself. The zip holds your addresses.

## Linux

The Linux build was made on Ubuntu 24.04 and needs that release or newer. It needs
`libxkbcommon-x11` and a keychain service (GNOME Keyring or KWallet).

## Releases

Pushing a tag that matches the version, such as `v0.4.0`, makes GitHub Actions build both
packages and publish the release. A tag such as `v0.4.0-rc.1` publishes a pre-release. Only the repository admin may create tags. Push the tag
with Git, signed in as the admin; do not create it from the Releases page, which would
publish an empty release first.

    git tag v0.4.0 origin/main
    git push origin v0.4.0

## Building from source

Each package holds the full source in `source/`, so you can read it and build your own
copy instead of running the one supplied. Run `build.ps1` (Windows, in PowerShell) or
`build.sh` (Linux). Both run the tests first and use the exact library versions in
`Cargo.lock`. The libraries are downloaded from crates.io and are not in the package.
If PowerShell blocks `build.ps1`, run `cargo build --release --locked` in the same folder.
Release packages are built by GitHub Actions, on Linux and Windows.

To cross-build the Windows program on Linux, run `./build-windows.sh`. Do not use plain
`cargo build --target x86_64-pc-windows-gnu`: with an older GNU linker the program it
makes crashes on start.

## License

PostThought is free software under the GNU General Public License, version 3 or (at your
option) any later version. It comes with no warranty. See LICENSE.

## Credits

The window is built with Slint, used under its GPL-3.0 license.
