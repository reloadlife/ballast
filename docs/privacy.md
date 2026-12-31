# Privacy

Ballast’s disk indexing, cleanup, and local health checks run on your Mac. The index, the growth history and the cleanup log stay in `~/Library/Application Support/Ballast`; nothing about your files leaves it.

**Anonymous usage data is on by default, and you can turn it off.** After the first scan, Home shows a notice with **Turn Off** and a link to exactly what's sent; Settings › Privacy changes it any time. Until that notice has been on screen, nothing is recorded, queued or sent, and no identifier exists. If you said **No Thanks** in an earlier version, it stays off. What it sends, all defined in [`Telemetry.swift`](../Sources/Ballast/Telemetry.swift):

| Event | When | Properties |
|---|---|---|
| `app_opened` | Ballast opens | whether the menu bar item is on |
| `scan_completed` | A startup-disk scan finishes | full or incremental, duration range, folder-count range, whether an update fell back to a full scan |
| `cleanup_completed` | A cleanup finishes | item-count range, size range, Trash or delete, Cleanup page / auto-clean / Shortcuts |
| `put_back_used` | Put Back restores a cleanup | none |
| `suggestion_section_viewed` | A Cleanup or Files section scrolls into view (once per section per run) | section name from a fixed list |
| `widget_installed` | A widget size appears on the desktop (once per size) | small, medium or large |
| `settings_changed` | A setting changes | which setting, and the new value only for switches and fixed choices (never folder lists or rules) |
| `feature_used` | Once per run: search, export, Find Duplicates, scanning another disk, What grew, Quick Look, Ask | which feature, never what was typed |
| `screen_opened` | A screen is opened (once per screen per run) | Home, storage pages (Disk, Big Files, Growth), developer pages (Projects, Tools), Performance, Clean Up, Health, Phone |
| `finding_acted_on` | You act on one of Home's findings or put it off (once per kind per run) | the kind of finding from a fixed list, never what it names, and which of the two |

Every event also carries a random identifier made when sharing started, Ballast's version and build, the macOS version (major.minor), Apple silicon or Intel, your language code ("en"), whether Full Disk Access is on, and the startup disk's size rounded to a common size ("512 GB"). Sizes, durations and counts are ranges ("1-10 GB", "10K-100K"). Paths, file, folder and app names, bundle identifiers, user and computer names, serial numbers and exact byte counts are never sent: every value is from a fixed list, a boolean or a version number, and anything else is dropped before it's queued.

Events wait in `telemetry-queue.json` (at most 500, dropped after three days) and go to [PostHog](https://posthog.com) over HTTPS about every half hour and at quit. Each asks PostHog not to create a person profile (`$process_person_profile: false`) and not to look up a location (`$geoip_disable: true`), and Ballast doesn't send an IP address, but PostHog sees the address a request comes from, as any server does. Settings › Privacy lists every event and property (generated from the same definitions), shows the queued events exactly as they'll be sent, and resets the identifier. Turning sharing off deletes the identifier and the queue. The daily auto-clean run only adds to the queue; it never goes online itself. Builds without a PostHog key, including `swift run` and forks, can't send at all.

## AI agents

If you connect an AI agent to Ballast's MCP server, what it asks for (folder names, paths, sizes) goes to that agent, and from there to the AI service it uses. Ballast itself sends nothing, and the server only runs when your agent starts it.

## Health checks (v0.6.0)

Storage and security checks run locally, when Home opens or you press **Check Again**. Drive identifiers and SMART metrics are not sent anywhere. Results remain in memory until the app exits.

**Review Packages** reads Homebrew installation receipts directly, without running Homebrew or contacting its servers. It lists supported package names and installed versions before any online request. **Check These Versions Online → Send and Check** sends only those names, versions and the `Homebrew` ecosystem to `https://api.osv.dev/v1/querybatch`; pagination may send the same packages with OSV page tokens. OSV sees your IP address. Paths, receipts, disk metrics and Mac app inventory are not uploaded. Consent is per check and separate from usage-data and update preferences. This uses an ephemeral session without cookies or a persistent response cache. Opening an advisory link contacts osv.dev in your browser.
