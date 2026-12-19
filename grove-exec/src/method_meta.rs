use grove_query::methods::MethodId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BaseNeed {
    Narrow,
    Whole,
    Output,
}

pub(crate) fn base_need(method: MethodId) -> BaseNeed {
    use MethodId::*;

    match method {
        ListMap | ListSumOver | ListAvgOver | ListMaxBy | ListMinBy | ListSum | ListAvg
        | ListMax | ListMin | ListLen | ListAny | ListAll | StringLen | BytesLen
        | OptionalIsSome | OptionalIsNone => BaseNeed::Narrow,
        StringContains | ListContains | StringStartsWith | StringEndsWith | StringToUpper
        | StringToLower | StringConcat | StringSplit | StringTrim | StringTrimLeft
        | StringTrimRight | InstantYear | InstantMonth | InstantDay | InstantHour
        | InstantMinute | InstantWeekday | InstantSecond | InstantEpoch | InstantToRfc3339
        | DurationAsSeconds | DurationAsMinutes | DurationAsHours | DurationAsDays | DecRoundDp
        | IntAbs | FloatAbs | DecAbs | DurationAbs | FloatIsNan | FloatIsFinite | FloatRound
        | FloatFloor | FloatCeil | ListJoin | ListUnique | ListIsUnique => BaseNeed::Whole,
        ListFilter | ListGroupBy | ListSortAsc | ListSortDesc | ListSortAscBy | ListSortDescBy
        | ListTake | ListSkip | ListFirst | ListNth | ListLast | ListReverse | ListFind
        | ListTakeBack | ListSkipBack | ListFlatten | ListExtend | ListCompact | ListTranspose
        | ListUniqueBy | OptionalUnwrap | OptionalUnwrapOr | OptionalMap | OptionalFlatten => {
            BaseNeed::Output
        }
    }
}

pub(crate) fn is_element_preserving(method: MethodId) -> bool {
    use MethodId::*;

    matches!(
        method,
        ListFilter
            | ListSortAsc
            | ListSortDesc
            | ListSortAscBy
            | ListSortDescBy
            | ListTake
            | ListSkip
            | ListLast
            | ListReverse
            | ListFind
            | ListTakeBack
            | ListSkipBack
            | ListFlatten
            | ListFirst
            | ListNth
            | ListCompact
            | ListTranspose
            | ListUnique
            | ListUniqueBy
            | OptionalUnwrap
            | OptionalFlatten
    )
}
