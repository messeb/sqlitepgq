CREATE PROPERTY GRAPH school
VERTEX TABLES (Student, University)
EDGE TABLES (
  know SOURCE KEY (src) REFERENCES Student (id)
       DESTINATION KEY (dst) REFERENCES Student (id)
       LABEL Knows,
  studyAt SOURCE KEY (student_id) REFERENCES Student (id)
          DESTINATION KEY (university_id) REFERENCES University (id)
          LABEL StudyAt
)
