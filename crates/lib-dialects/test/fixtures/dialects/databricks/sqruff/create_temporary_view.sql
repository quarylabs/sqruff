CREATE TEMPORARY VIEW customer_updates_clean (
    CONSTRAINT valid_customer_phone
    EXPECT (
        operation = 'DELETE'
        OR is_valid_phone
        OR is_legacy
    )
    ON VIOLATION DROP ROW,
    CONSTRAINT valid_process_date
    EXPECT (is_valid_process_date)
    ON VIOLATION FAIL UPDATE
)
AS
SELECT
    * EXCEPT (
        process_date,
        process_date_ts
    ),
    process_date_ts AS process_date
FROM STREAM customer_updates_validated;

CREATE TEMPORARY VIEW contacts_clean (
    name COMMENT 'Contact full name',
    email,
    CONSTRAINT valid_contact_phone
    EXPECT (operation = 'DELETE' OR is_valid_phone)
    ON VIOLATION DROP ROW,
    CONSTRAINT valid_email
    EXPECT (email IS NOT NULL)
)
AS
SELECT *
FROM STREAM contacts_validated;
