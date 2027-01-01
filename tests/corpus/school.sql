-- Source: https://duckpgq.org/documentation/pattern_matching/ (Element syntax)
CREATE TABLE Student (id BIGINT PRIMARY KEY, name VARCHAR);
CREATE TABLE University (id BIGINT PRIMARY KEY, name VARCHAR);
CREATE TABLE know (src BIGINT, dst BIGINT, since INTEGER);
CREATE TABLE studyAt (student_id BIGINT, university_id BIGINT);
INSERT INTO Student VALUES (1, 'Ana'), (2, 'Ben'), (3, 'Cas'), (4, 'Dee');
INSERT INTO University VALUES (10, 'UvA'), (11, 'VU');
INSERT INTO know VALUES (1, 2, 2019), (2, 3, 2021), (3, 4, 2023), (1, 3, 2020);
INSERT INTO studyAt VALUES (1, 10), (2, 11);
