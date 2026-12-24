CREATE TABLE requests (
  id TEXT PRIMARY KEY,
  paper_ref TEXT NOT NULL,
  actor TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  state TEXT NOT NULL DEFAULT 'queued',
  attempts INTEGER NOT NULL DEFAULT 0,
  claim TEXT,
  lease_until INTEGER,
  result TEXT
);
--> statement-breakpoint
CREATE INDEX requests_queue ON requests (state, created_at);
--> statement-breakpoint
CREATE INDEX requests_actor ON requests (actor, created_at);
--> statement-breakpoint
CREATE INDEX requests_expiry ON requests (expires_at);
