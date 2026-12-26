SELECT email FROM example INDEXED BY example_email;
SELECT e.email FROM example AS e INDEXED BY example_email WHERE e.email = 'a';
SELECT email FROM example NOT INDEXED;
SELECT a.id FROM a INDEXED BY idx_a JOIN b NOT INDEXED ON a.id = b.id;
DELETE FROM example INDEXED BY example_email WHERE email = 'a';
UPDATE example INDEXED BY example_email SET email = 'b' WHERE email = 'a';
UPDATE example AS e NOT INDEXED SET email = 'b' WHERE e.email = 'a';
