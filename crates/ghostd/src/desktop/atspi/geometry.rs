//! Read geometry only for the requested page. Never turn an AT-SPI rectangle
//! into input. The Shell independently checks which process owns the focus.
use super::{Atspi, Bus, Failure, Node, native};
use crate::desktop::targets::Choice;

pub(in crate::desktop) struct Geometry {
    pub pid: u32,
    pub window: [i32; 4],
    pub controls: Vec<(u64, [i32; 4])>,
    bus: Bus,
    observed: Vec<(Node, [i32; 4])>,
}

impl Geometry {
    /// Some toolkits scroll without an event. Recheck only the small set of
    /// objects on display before renewing the Shell lease.
    pub async fn unchanged(&self) -> bool {
        for (node, rect) in &self.observed {
            if native::bounds(&self.bus, node).await != Some(*rect) {
                return false;
            }
        }
        true
    }
}

impl Atspi {
    pub(in crate::desktop) fn invalidated(
        &self,
    ) -> Result<impl Future<Output = ()> + Send + 'static + use<>, Failure> {
        let epoch = self.last.as_ref().ok_or(Failure::Changed)?.epoch;
        if self.events.generation() != epoch {
            return Err(Failure::Changed);
        }
        Ok(self.events.changed_since(epoch))
    }

    pub(in crate::desktop) async fn geometry(
        &mut self,
        choices: &[&Choice],
    ) -> Result<Option<Geometry>, Failure> {
        // Even if the toolkit missed a focus event, a same-sized second
        // window in this process must not inherit the original aliases.
        let fresh = self.read().await?;
        let last = self.last.as_ref().ok_or(Failure::Changed)?;
        if fresh != *last {
            return Err(Failure::Changed);
        }
        let window = &last.scope.window;
        let Ok(reply) = self
            .bus
            .0
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetConnectionUnixProcessID",
                &(window.bus.as_str(),),
            )
            .await
        else {
            return Ok(None);
        };
        let Ok(pid) = reply.body().deserialize::<u32>() else {
            return Ok(None);
        };
        let Some(frame) = native::bounds(&self.bus, window).await else {
            return Ok(None);
        };
        let mut geometry = Geometry {
            pid,
            window: frame,
            controls: Vec::new(),
            bus: Bus(self.bus.0.clone()),
            observed: vec![(window.clone(), frame)],
        };
        let prefix = format!("{}/{}/", self.session, self.generation);
        for choice in choices {
            let object = choice
                .target
                .object
                .strip_prefix(&prefix)
                .ok_or(Failure::Changed)?;
            let index = last
                .candidates
                .iter()
                .position(|c| c.object == object)
                .ok_or(Failure::Changed)?;
            if self.qualify(&last.candidates[index]) != choice.target {
                return Err(Failure::Changed);
            }
            let node = &last.scope.entries[index].node;
            if let Some(rect) = native::bounds(&self.bus, node).await {
                geometry.controls.push((choice.number, rect));
                geometry.observed.push((node.clone(), rect));
            }
        }
        self.events.check(&self.bus.0, last.epoch).await?;
        self.events.scope_objects(&window.bus);
        Ok(Some(geometry))
    }
}
