CREATE TABLE request_viewers (
  id TEXT PRIMARY KEY,
  request_id TEXT NOT NULL REFERENCES requests(id) ON DELETE CASCADE,
  viewer_hash TEXT NOT NULL,
  actor TEXT,
  created_at INTEGER NOT NULL
);
--> statement-breakpoint
CREATE INDEX viewers_job ON request_viewers(request_id);
--> statement-breakpoint
CREATE INDEX viewers_actor ON request_viewers(actor);
