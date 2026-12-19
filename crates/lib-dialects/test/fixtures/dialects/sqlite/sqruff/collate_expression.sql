SELECT email = trim(email) COLLATE BINARY FROM example;
SELECT email COLLATE NOCASE = 'a@b.com' FROM example;
SELECT email FROM example ORDER BY email COLLATE RTRIM DESC;
SELECT email FROM example WHERE email COLLATE NOCASE LIKE '%@example.com';
