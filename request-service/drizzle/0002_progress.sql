ALTER TABLE requests ADD COLUMN run_id TEXT;
--> statement-breakpoint
ALTER TABLE requests ADD COLUMN run_attempt TEXT;
--> statement-breakpoint
ALTER TABLE requests ADD COLUMN progress TEXT;
--> statement-breakpoint
ALTER TABLE requests ADD COLUMN progress_checked_at INTEGER;
