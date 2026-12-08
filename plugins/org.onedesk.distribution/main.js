// Releases (发行和订阅, stage 3, docs/blueprint/stages/3-distribution.md; 插-27 to 插-34): a publisher's listing page
// makes a signed release list for a folder anyone can reach; a reader's subscription page checks it, brings its files
// here and asks the framework to install or import them; the market shows all of it in one place, with the official
// release place and the plugin packages in authorized folders (the local market it replaces, 插-30). Stage 6.5 (§6.4,
// §7.5): a list may also carry calls — the inbox puts them in a listing's folder and has the list made again
// (`onedesk.release/1`); a subscription screens each one with the register's strategy before it fetches it.
// Sandbox rules: no console, timers or fetch; everything goes through ctx.host.

import { generateAction, listingEvent, listingsAction, migrateListing, refreshAction, renderListing } from "./listing.js";
import { checkAllAction, marketEvent, officialState, renderMarket } from "./market.js";
import { checkAction, renderSubscription, subscriptionEvent } from "./subscription.js";
import { PLUGIN, newerApp, tr } from "./shared.js";

export default {
  activate(host) {
    host.trees.handle("market", {
      async children(ctx, parentKey) {
        if (parentKey) return { nodes: [] };
        const official = await officialState(ctx);
        const app = official && newerApp(official.list, official.appVersion);
        return {
          nodes: [{ key: "all", label: tr(ctx, "node.market"), icon: "store", expandable: false, target: `node:${PLUGIN}:market/all`, ...(app ? { badge: tr(ctx, "badge.newApp") } : {}) }],
        };
      },
      async path(ctx, key) {
        return [key];
      },
    });
    // 0.1.0 kept "myself" as an empty signer, which the dropdown shows as nothing chosen.
    host.kinds.handle("listing", { migrate: migrateListing });
    host.pages.handle("browse", { render: renderMarket, onEvent: marketEvent });
    host.pages.handle("listing", { render: renderListing, onEvent: listingEvent });
    host.pages.handle("subscription", { render: renderSubscription, onEvent: subscriptionEvent });
    host.actions.handle("generate", generateAction);
    host.actions.handle("check", checkAction);
    host.actions.handle("checkAll", checkAllAction);
    // Stage 6.5 §6.4 (D714): `onedesk.release/1`, for the inbox's "send via my release place".
    host.actions.handle("listings", listingsAction);
    host.actions.handle("refresh", refreshAction);
  },
};
