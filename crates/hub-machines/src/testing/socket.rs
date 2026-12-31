use std::convert::Infallible;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_util::{Sink, Stream};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub struct FakeSocket<M, E> {
    heard: UnboundedReceiver<M>,
    sent: UnboundedSender<M>,
    error: PhantomData<fn() -> E>,
}

pub struct FarEnd<M> {
    pub says: UnboundedSender<M>,
    pub got: UnboundedReceiver<M>,
}

pub fn fake_socket<M, E>() -> (FakeSocket<M, E>, FarEnd<M>) {
    let (says, heard) = unbounded_channel();
    let (sent, got) = unbounded_channel();
    let error = PhantomData;
    let socket = FakeSocket { heard, sent, error };
    (socket, FarEnd { says, got })
}

impl<M, E> Stream for FakeSocket<M, E> {
    type Item = Result<M, E>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.heard.poll_recv(cx).map(|message| message.map(Ok))
    }
}

impl<M, E> Sink<M> for FakeSocket<M, E> {
    type Error = Infallible;

    fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn start_send(self: Pin<&mut Self>, message: M) -> Result<(), Infallible> {
        let _ = self.sent.send(message);
        Ok(())
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }
}
