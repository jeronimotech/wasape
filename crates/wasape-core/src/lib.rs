//! Sans-I/O core of the wasape protocol engine: framing, Noise handshake,
//! binary node codec, JIDs, Signal sessions, media crypto and app-state sync.
//!
//! This crate never touches the network or the disk, and must never panic on
//! hostile input.
