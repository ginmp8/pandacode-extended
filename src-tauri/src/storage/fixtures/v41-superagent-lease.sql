CREATE TRIGGER IF NOT EXISTS sa_project_lease_insert
 BEFORE INSERT ON sa_assignments
 WHEN NEW.state='running' AND EXISTS(
   SELECT 1 FROM sa_assignments a
   JOIN sa_tickets previous ON previous.id=a.ticket_id
   JOIN sa_tickets incoming ON incoming.id=NEW.ticket_id
   LEFT JOIN sessions previous_session ON previous_session.id=a.session_id
   LEFT JOIN sessions incoming_session ON incoming_session.id=NEW.session_id
   WHERE a.state='running' AND (
     previous.project_id=incoming.project_id
     OR previous.project_id=incoming_session.project_id
     OR previous_session.project_id=incoming.project_id
     OR previous_session.project_id=incoming_session.project_id
     OR previous_session.id IS NULL OR incoming_session.id IS NULL
   )
 )
 BEGIN SELECT RAISE(ABORT,'SuperAgent project already has an active assignment'); END;
CREATE TRIGGER IF NOT EXISTS sa_project_lease_update
 BEFORE UPDATE OF state ON sa_assignments
 WHEN NEW.state='running' AND EXISTS(
   SELECT 1 FROM sa_assignments a
   JOIN sa_tickets previous ON previous.id=a.ticket_id
   JOIN sa_tickets incoming ON incoming.id=NEW.ticket_id
   LEFT JOIN sessions previous_session ON previous_session.id=a.session_id
   LEFT JOIN sessions incoming_session ON incoming_session.id=NEW.session_id
   WHERE a.id<>NEW.id AND a.state='running' AND (
     previous.project_id=incoming.project_id
     OR previous.project_id=incoming_session.project_id
     OR previous_session.project_id=incoming.project_id
     OR previous_session.project_id=incoming_session.project_id
     OR previous_session.id IS NULL OR incoming_session.id IS NULL
   )
 )
 BEGIN SELECT RAISE(ABORT,'SuperAgent project already has an active assignment'); END;
