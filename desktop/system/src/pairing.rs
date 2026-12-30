//! The codes of the Bluetooth devices that ask for one while they pair, as keyboards do.
use async_channel::{Receiver, Sender};
use zbus::zvariant::{ObjectPath, OwnedObjectPath};

/// Where BlueZ finds who talks with the person while a device pairs.
pub const AGENT: &str = "/varco/pairing";

/// What a device wants from the person while it pairs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Code {
    /// To type on the device, with Enter. How many of its characters have arrived there.
    Type(String, usize),
    /// Whether the device shows this number too. Any answer is a yes.
    Same(String),
    /// The code the device has, or is known to have.
    Tell,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
pub enum Refusal {
    #[zbus(error)]
    Bus(zbus::Error),
    Rejected(String),
}

/// Answers BlueZ for one device, while it pairs. No answer to come, once `answer` is closed, is a no.
pub struct Agent { pub device: OwnedObjectPath, pub ask: Sender<Code>, pub answer: Receiver<String> }

impl Agent {
    fn ours(&self, device: &ObjectPath<'_>) -> Result<(), Refusal> {
        if self.device.as_str() == device.as_str() { Ok(()) } else { Err(Refusal::Rejected("Another device is pairing".into())) }
    }

    async fn answer(&self, device: &ObjectPath<'_>, code: Code) -> Result<String, Refusal> {
        self.ours(device)?;
        let _ = self.ask.send(code).await;
        self.answer.recv().await.map_err(|_| Refusal::Rejected("Cancelled".into()))
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    async fn request_pin_code(&self, device: ObjectPath<'_>) -> Result<String, Refusal> {
        self.answer(&device, Code::Tell).await
    }

    async fn request_passkey(&self, device: ObjectPath<'_>) -> Result<u32, Refusal> {
        let code = self.answer(&device, Code::Tell).await?;
        code.trim().parse().ok().filter(|code| *code <= 999_999).ok_or_else(|| Refusal::Rejected("A code of up to six digits is needed".into()))
    }

    async fn request_confirmation(&self, device: ObjectPath<'_>, passkey: u32) -> Result<(), Refusal> {
        self.answer(&device, Code::Same(format!("{passkey:06}"))).await.map(drop)
    }

    async fn display_pin_code(&self, device: ObjectPath<'_>, code: String) -> Result<(), Refusal> {
        self.ours(&device)?;
        let _ = self.ask.send(Code::Type(code, 0)).await;
        Ok(())
    }

    /// Again for each key that arrives.
    async fn display_passkey(&self, device: ObjectPath<'_>, passkey: u32, entered: u16) -> Result<(), Refusal> {
        self.ours(&device)?;
        let _ = self.ask.send(Code::Type(format!("{passkey:06}"), entered.into())).await;
        Ok(())
    }

    // The person has just asked to pair this one.
    fn request_authorization(&self, device: ObjectPath<'_>) -> Result<(), Refusal> { self.ours(&device) }
    fn authorize_service(&self, device: ObjectPath<'_>, _service: String) -> Result<(), Refusal> { self.ours(&device) }
    // The call to Pair ends with an error of its own.
    fn cancel(&self) {}
    fn release(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_answers_for_its_own_device_until_the_person_gives_up() {
        let (ask, asked) = async_channel::unbounded();
        let (say, answer) = async_channel::unbounded();
        let agent = Agent { device: OwnedObjectPath::try_from("/a").unwrap(), ask, answer };
        let (device, other) = (|| ObjectPath::try_from("/a").unwrap(), ObjectPath::try_from("/b").unwrap());
        zbus::block_on(agent.display_passkey(device(), 1234, 2)).unwrap();
        assert_eq!(asked.try_recv().unwrap(), Code::Type("001234".into(), 2));
        for (typed, right) in [("0042", true), ("4 2", false), ("1000000", false)] {
            say.try_send(typed.into()).unwrap();
            assert_eq!(zbus::block_on(agent.request_passkey(device())).ok(), right.then_some(42));
            assert_eq!(asked.try_recv().unwrap(), Code::Tell);
        }
        assert!(zbus::block_on(agent.request_confirmation(other, 7)).is_err() && asked.is_empty());
        say.close();
        assert!(zbus::block_on(agent.request_confirmation(device(), 7)).is_err());
        assert_eq!(asked.try_recv().unwrap(), Code::Same("000007".into()));
    }
}
