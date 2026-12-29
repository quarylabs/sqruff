CREATE TEMPORARY VIEW contacts_validated
AS
SELECT
    id,
    firstName,
    lastName,
    email,
    phone
FROM STREAM contact WITH (readChangeFeed=true)
WHERE _change_type IN ('insert', 'update_postimage', 'delete');

SELECT * FROM STREAM source_table WITH (SKIPCHANGECOMMITS);

SELECT * FROM STREAM source_table WITH (SKIPCHANGECOMMITS=TRUE) AS s;

SELECT * FROM STREAM source_table AS s WITH (SKIPCHANGECOMMITS=TRUE);

SELECT with.renamed FROM (SELECT 1) with (renamed);

SELECT with.`renamed` FROM (SELECT 1) with (`renamed`);
