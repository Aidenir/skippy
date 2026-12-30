/// The bytes of a terminal, in one binary frame.
///
/// ```text
/// 1 byte   kind: 1 output, 2 output after a reset, 3 input
/// 4 bytes  channel, highest byte first
/// 8 bytes  position, highest byte first (not for input)
/// the rest is the terminal's own bytes
/// ```
///
/// Matches `TerminalFrame` in the Swift package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalFrame {
    /// From the server.
    Output(TerminalOutput),
    /// From the client. It is not sent again after a lost connection, because
    /// nobody can tell whether it arrived.
    Input { channel: u32, bytes: Vec<u8> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalOutput {
    pub channel: u32,
    /// How much output the terminal had before these bytes. The client adds their
    /// number to it, and gives the sum as `after` when it attaches again.
    pub position: u64,
    /// The client empties its screen first. The bytes then draw it again.
    pub reset: bool,
    pub bytes: Vec<u8>,
}

const OUTPUT: u8 = 1;
const OUTPUT_AFTER_RESET: u8 = 2;
const INPUT: u8 = 3;

impl TerminalFrame {
    pub fn encode(&self) -> Vec<u8> {
        let mut frame = Vec::new();
        match self {
            Self::Output(output) => {
                frame.push(if output.reset {
                    OUTPUT_AFTER_RESET
                } else {
                    OUTPUT
                });
                frame.extend(output.channel.to_be_bytes());
                frame.extend(output.position.to_be_bytes());
                frame.extend(&output.bytes);
            }
            Self::Input { channel, bytes } => {
                frame.push(INPUT);
                frame.extend(channel.to_be_bytes());
                frame.extend(bytes);
            }
        }
        frame
    }

    /// Returns nothing when this is not a frame of a terminal.
    pub fn decode(frame: &[u8]) -> Option<Self> {
        let (kind, rest) = frame.split_first()?;
        let (channel, rest) = rest.split_first_chunk()?;
        let channel = u32::from_be_bytes(*channel);
        match *kind {
            OUTPUT | OUTPUT_AFTER_RESET => {
                let (position, bytes) = rest.split_first_chunk()?;
                Some(Self::Output(TerminalOutput {
                    channel,
                    position: u64::from_be_bytes(*position),
                    reset: *kind == OUTPUT_AFTER_RESET,
                    bytes: bytes.to_vec(),
                }))
            }
            INPUT => Some(Self::Input {
                channel,
                bytes: rest.to_vec(),
            }),
            _ => None,
        }
    }
}
