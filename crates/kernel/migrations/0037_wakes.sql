-- 0037: stage 6 §10.2 (补-28, D578). Alarms: at most one per resource — when it is woken and on which device. Synced
-- (aux wake): every copy knows the alarm, only `device` rings it. `set_at` is when it was set (the newest wins).
CREATE TABLE wakes (
  resource TEXT PRIMARY KEY,
  at       INTEGER NOT NULL,
  device   TEXT NOT NULL,
  set_at   INTEGER NOT NULL
);
CREATE INDEX wakes_device_at ON wakes (device, at);
