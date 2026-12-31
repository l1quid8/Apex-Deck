use super::*;

// Complete the same number comparison, signed join and renewal both for
// archived sources and for computers reading their own copy of the page.
pub(super) fn join(
    computer: Installation<'_>,
    mobile: Installation<'_>,
    pc: &mut Replica<'_>,
    phone: &mut Replica<'_>,
    home: &mut Replica<'_>,
) -> Result<[u8; 16], String> {
    let Site::Computer(device) = computer.site else {
        panic!("expected computer installation")
    };
    let now = now_ms();
    let (attempt, pins) = pc.begin(now)?;
    let other = phone.pins_for(device)?;
    let left = PendingMatch::begin(Side::Computer, attempt.binding(&pins)?)?;
    let right = PendingMatch::begin(Side::Phone, attempt.binding(&other)?)?;
    let commitment = left.commitment();
    let left = left.lock(right.commitment())?;
    let right = right.lock(commitment)?;
    let reveal = left.reveal();
    let code = left.finish(right.reveal())?;
    let selection = attempt.selection(&other, right.finish(reveal)?, &code.digits())?;
    let choice = sign(mobile.signer, &selection)?;
    let yes = attempt.confirmation(&pins, &code, &choice, now)?;
    let join = pc.confirm(&code, &choice, &sign(computer.signer, &yes)?, now)?;
    let entry = phone.accept_join(join, mobile.signer, now)?;
    pc.apply(entry.clone(), now)?;
    home.apply(entry, now)?;
    let renewal = Renewal {
        issued: now,
        signatures: vec![
            phone.attest(now, mobile.signer, now)?,
            pc.attest(now, computer.signer, now)?,
        ],
    };
    pc.renew(renewal.clone(), now)?;
    phone.renew(renewal.clone(), now)?;
    home.renew(renewal, now)?;
    Ok(attempt.id)
}
