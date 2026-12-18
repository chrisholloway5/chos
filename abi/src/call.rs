//! System call numbers and result codes.
//!
//! Numbers are permanent: never reuse or renumber one. Codes travel as plain
//! `u32` and are checked on arrival, because the sender is not trusted.

macro_rules! codes {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $value:literal,)+ }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u32)]
        pub enum $name { $($(#[$vdoc])* $variant = $value,)+ }

        impl $name {
            /// Every valid value, in order.
            pub const ALL: &'static [$name] = &[$($name::$variant,)+];

            /// Turns an untrusted number into a known code.
            pub const fn from_u32(value: u32) -> Option<Self> {
                match value { $($value => Some($name::$variant),)+ _ => None }
            }
        }
    };
}

codes! {
    /// What a program can ask the kernel to do.
    ///
    /// Files, network, screen and input are not here on purpose. They are
    /// services outside the kernel, reached through channels.
    Call {
        /// Does nothing. Used for speed and health checks.
        Nop = 0,
        /// Get memory pages. Returns a handle.
        PageAlloc = 1,
        /// Give memory pages back. They are zeroed before reuse.
        PageFree = 2,
        /// Give another program a handle to something this one holds.
        HandleShare = 3,
        /// Make a weaker copy of a handle: fewer rights or a smaller range.
        HandleNarrow = 4,
        /// Cancel a handle and every copy made from it.
        HandleRevoke = 5,
        /// Start a task.
        TaskStart = 6,
        /// End a task.
        TaskEnd = 7,
        /// Wait for a task or a channel.
        Wait = 8,
        /// Create a channel between two programs.
        ChannelOpen = 9,
        /// Send one message on a channel.
        ChannelSend = 10,
        /// Take one message from a channel.
        ChannelReceive = 11,
        /// Read the clock.
        ClockRead = 12,
        /// Write a line to the system log.
        Log = 13,
        /// Give up a handle of my own. Needs no right. Copies made from it stop too.
        HandleClose = 14,
        /// Get 24 bytes nobody can guess. Waits until the kernel has enough to make them.
        Random = 15,
    }
}

codes! {
    /// How a request ended.
    Status {
        Ok = 0,
        /// The call number is unknown, or not built yet.
        Unsupported = 1,
        /// The handle was never issued to this caller.
        BadHandle = 2,
        /// The handle was valid once, but has been cancelled or its owner restarted.
        StaleHandle = 3,
        /// The handle is valid but does not allow this.
        NotAllowed = 4,
        /// The request reaches outside the handle's range.
        OutOfRange = 5,
        /// An argument makes no sense.
        BadArgument = 6,
        /// Out of memory, or over the caller's limit.
        NoSpace = 7,
        /// The time limit passed before the work was done.
        TimedOut = 8,
        /// The id is too old for the kernel to know whether it was already done.
        /// It was not done now.
        Forgotten = 9,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_numbers_round_trip_and_unknown_ones_are_refused() {
        for &call in Call::ALL {
            assert_eq!(Call::from_u32(call as u32), Some(call));
        }
        for &status in Status::ALL {
            assert_eq!(Status::from_u32(status as u32), Some(status));
        }
        assert_eq!(Call::from_u32(Call::ALL.len() as u32), None);
        assert_eq!(Call::from_u32(u32::MAX), None);
        assert_eq!(Status::from_u32(u32::MAX), None);
    }
}
