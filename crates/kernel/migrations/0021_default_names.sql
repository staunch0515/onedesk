-- Stage 0 wrap-up (the user, 2026-11-27): the environment and the configuration node every workspace starts with were named
-- `Default` and `Workspace`, English in every language. They are named by a key now (`core:env.default`,
-- `core:config.default`) that the interface says in its language, the way the default resource tree is. Only the
-- two roots the kernel made and nobody renamed; the search index keeps the name with the resource.
UPDATE search SET name = 'core:env.default'
  WHERE rowid IN (SELECT rowid FROM resources WHERE kind = 'core:env' AND parent_id IS NULL AND name = 'Default');
UPDATE resources SET name = 'core:env.default' WHERE kind = 'core:env' AND parent_id IS NULL AND name = 'Default';
UPDATE search SET name = 'core:config.default'
  WHERE rowid IN (SELECT rowid FROM resources WHERE kind = 'core:config' AND parent_id IS NULL AND name = 'Workspace');
UPDATE resources SET name = 'core:config.default' WHERE kind = 'core:config' AND parent_id IS NULL AND name = 'Workspace';
