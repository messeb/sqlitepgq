-- Small hand-made social graph modeled on the LDBC SNB Person/Person_knows_person
-- tables used in https://duckpgq.org/documentation/sql_pgq/ (offline, deterministic).
-- Contains a cycle (Jan->Ali->Otto->Jan), a self-contained island (Zoe<->Yan), a sink (Hans)
-- and an isolated vertex (Ivy).
CREATE TABLE Person (id BIGINT PRIMARY KEY, firstName VARCHAR, lastName VARCHAR, age INTEGER, city VARCHAR);
CREATE TABLE Person_knows_person (person1id BIGINT, person2id BIGINT, creationDate VARCHAR, weight INTEGER);
INSERT INTO Person VALUES
 (1, 'Jan',  'Bakker', 34, 'Amsterdam'),
 (2, 'Ali',  'Khan',   28, 'Rotterdam'),
 (3, 'Otto', 'Weber',  45, 'Berlin'),
 (4, 'Bryn', 'Jones',  23, 'Cardiff'),
 (5, 'Hans', 'Muller', 51, 'Berlin'),
 (6, 'Mia',  'Rossi',  31, 'Milan'),
 (7, 'Lea',  'Dubois', 39, 'Paris'),
 (8, 'Zoe',  'Smith',  27, 'London'),
 (9, 'Yan',  'Chen',   33, 'London'),
 (10,'Ivy',  'Brown',  60, NULL);
INSERT INTO Person_knows_person VALUES
 (1, 2, '2010-03-01', 3),
 (1, 3, '2012-06-14', 1),
 (1, 4, '2012-09-23', 5),
 (1, 5, '2012-06-30', 2),
 (2, 3, '2011-01-15', 4),
 (3, 1, '2013-02-02', 2),
 (3, 6, '2014-05-05', 1),
 (4, 6, '2015-07-07', 3),
 (6, 7, '2016-08-08', 2),
 (7, 5, '2017-09-09', 1),
 (4, 1, '2018-10-10', 6),
 (8, 9, '2019-11-11', 1),
 (9, 8, '2020-12-12', 1);
-- quoting edge case: apostrophe in a name (isolated vertex)
INSERT INTO Person VALUES (11, 'D''Arcy', 'O''Neil', 41, 'Dublin');
