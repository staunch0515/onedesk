# org.onedesk.distribution

## 0.2.0 (stage 6.5, D714)

- Calls (征集) in a release place: the listing page lists the `.odletter` calls in its folder (subject, due, whether
  the list names them; withdrawn like any file). The inbox can put a call into a listing's folder and have its list
  made again, through the new interface `onedesk.release/1` (`listings`, `refresh`).
- A subscription's check screens each call the list names with the inbox's strategy (`onedesk.screen/1`) before
  fetching it: what matches is fetched, checked against its size and SHA-256, and handed to the kernel to take
  (`letters.receive`); what does not is listed with why, with “Take it anyway”. Calls have their own column on the
  subscription page. Needs `requires.letters.receive` and a OneDesk with stage 6.5.

## 0.1.2

- Takes over the release lists made by 0.1.0 and 0.1.1 (`upgradesFrom`): without it they stayed on the old version, which
  still could not choose “Myself”. Their empty signer becomes “Myself”.

## 0.1.1

- The release list's “Signed in the name of” can now choose “Myself”: the option had an empty value, which the dropdown
  takes as nothing chosen (stage 3 用过).

## 0.1.0 (stage 3)

- First version: release lists (发行目录), subscriptions (订阅) and the market (市场), which takes over the local plugin
  market `org.onedesk.market` (插-30). See `docs/blueprint/stages/3-distribution.md`.
