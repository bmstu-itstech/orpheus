#import <MediaPlayer/MediaPlayer.h>
#include "cpp/systemmedia.h"
#include <QPointer>
#include <cmath>

SystemMedia::~SystemMedia() { update({}, {}, {}, false, 0, 0); }

void SystemMedia::update(QString item, QString title, QString artist, bool playing,
                         double position, double duration) {
    if (item.isEmpty() && !targets) return;
    auto *center = [MPNowPlayingInfoCenter defaultCenter];
    if (item.isEmpty()) {
        NSArray *pairs = (NSArray *)targets;
        for (NSArray *pair in pairs) [(MPRemoteCommand *)pair[0] removeTarget:pair[1]];
        [pairs release];
        targets = nullptr;
        center.playbackState = MPNowPlayingPlaybackStateStopped;
        center.nowPlayingInfo = nil;
        lastItem.clear();
        return;
    }
    if (!targets) {
        NSMutableArray *pairs = [[NSMutableArray alloc] init];
        targets = pairs;
        auto *remote = [MPRemoteCommandCenter sharedCommandCenter];
        QPointer<SystemMedia> owner(this);
        auto add = [pairs](MPRemoteCommand *cmd, QString action, QPointer<SystemMedia> receiver) {
            id token = [cmd addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent *) {
                if (!receiver) return MPRemoteCommandHandlerStatusNoActionableNowPlayingItem;
                QMetaObject::invokeMethod(receiver.data(), [receiver,action] {
                    if (receiver) Q_EMIT receiver->requested(action);
                }, Qt::QueuedConnection);
                return MPRemoteCommandHandlerStatusSuccess;
            }];
            cmd.enabled = YES;
            [pairs addObject:@[cmd,token]];
        };
        add(remote.playCommand,"play",owner); add(remote.pauseCommand,"pause",owner);
        add(remote.togglePlayPauseCommand,"toggle",owner);
        add(remote.nextTrackCommand,"next",owner); add(remote.previousTrackCommand,"prev",owner);
    }
    const double expected = lastPosition + (lastPlaying && clock.isValid() ? clock.elapsed()/1000. : 0.);
    if (item == lastItem && title == lastTitle && artist == lastArtist && playing == lastPlaying
        && duration == lastDuration && std::abs(position-expected) < .75) return;
    center.nowPlayingInfo = @{MPMediaItemPropertyTitle:title.toNSString(),
                              MPMediaItemPropertyArtist:artist.toNSString(),
                              MPMediaItemPropertyPlaybackDuration:@(duration),
                              MPNowPlayingInfoPropertyElapsedPlaybackTime:@(position),
                              MPNowPlayingInfoPropertyPlaybackRate:@(playing ? 1. : 0.)};
    center.playbackState = playing ? MPNowPlayingPlaybackStatePlaying : MPNowPlayingPlaybackStatePaused;
    lastItem=item; lastTitle=title; lastArtist=artist; lastPlaying=playing;
    lastPosition=position; lastDuration=duration; clock.start();
}
