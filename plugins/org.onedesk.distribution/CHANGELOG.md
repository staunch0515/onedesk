# org.onedesk.distribution

## 0.1.2

- Takes over the release lists made by 0.1.0 and 0.1.1 (`upgradesFrom`): without it they stayed on the old version, which
  still could not choose “Myself”. Their empty signer becomes “Myself”.

## 0.1.1

- The release list's “Signed in the name of” can now choose “Myself”: the option had an empty value, which the dropdown
  takes as nothing chosen (stage 3 用过).

## 0.1.0 (stage 3)

- First version: release lists (发行目录), subscriptions (订阅) and the market (市场), which takes over the local plugin
  market `org.onedesk.market` (插-30). See `docs/blueprint/stages/3-distribution.md`.
