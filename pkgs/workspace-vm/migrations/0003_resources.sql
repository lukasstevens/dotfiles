-- NULL keeps the value built into the VM profile.
ALTER TABLE workspace ADD COLUMN cpus INTEGER;
ALTER TABLE workspace ADD COLUMN memory_mib INTEGER;
