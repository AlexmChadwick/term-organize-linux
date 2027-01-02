//! Every phrase quoted in a review of this parser, with the exact result it
//! should give. Add new reports here so a fix cannot undo an earlier one.

use super::*;

// An empty result means the survey stays as it was.
const REPORTED: &[(&str, &str)] = &[
    // Commitments after an exception, and lists of weekdays.
    ("No classes on Mondays except co-op 9-5", "[Mon 09:00-17:00 'co-op']"),
    ("No classes on Mondays except co-op 2-4pm", "[Mon 14:00-16:00 'co-op']"),
    ("No classes on Mondays except internship 9-5", "[Mon 09:00-17:00 'internship']"),
    ("No classes on Mondays except internship 2-4pm", "[Mon 14:00-16:00 'internship']"),
    ("No classes on Mondays except my shifts 9-5", "[Mon 09:00-17:00 'shifts']"),
    ("No classes on Mondays except my shifts 2-4pm", "[Mon 14:00-16:00 'shifts']"),
    ("No classes on Mondays except my meetings 9-5", "[Mon 09:00-17:00 'meetings']"),
    ("No classes on Mondays except my meetings 2-4pm", "[Mon 14:00-16:00 'meetings']"),
    ("No classes on Mondays except research 9-5", "[Mon 09:00-17:00 'research']"),
    ("No classes on Mondays except research 2-4pm", "[Mon 14:00-16:00 'research']"),
    ("No classes on Mondays except soccer 9-5", "[Mon 09:00-17:00 'soccer']"),
    ("No classes on Mondays except soccer 2-4pm", "[Mon 14:00-16:00 'soccer']"),
    ("No classes on Mondays except volleyball 9-5", "[Mon 09:00-17:00 'volleyball']"),
    ("No classes on Mondays except volleyball 2-4pm", "[Mon 14:00-16:00 'volleyball']"),
    ("No classes on Mondays except therapy 9-5", "[Mon 09:00-17:00 'therapy']"),
    ("No classes on Mondays except therapy 2-4pm", "[Mon 14:00-16:00 'therapy']"),
    ("No classes on Mondays except church 9-5", "[Mon 09:00-17:00 'church']"),
    ("No classes on Mondays except church 2-4pm", "[Mon 14:00-16:00 'church']"),
    ("No classes on Mondays except I'm busy 9-5", "[Mon 09:00-17:00 'busy']"),
    ("No classes on Mondays except I'm busy 2-4pm", "[Mon 14:00-16:00 'busy']"),
    ("No classes on Mondays unless it works 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except I have time 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("I can take classes 6-8pm on Tuesdays and 5-7pm on Thursdays", ""),
    ("I'm free 2-4pm on Mondays and 6-8pm on Wednesdays", ""),
    ("I won't be babysitting 6-8pm on Tuesdays and 6-8pm on Thursdays", ""),
    ("I'm open to classes Tuesdays 6-8pm and on Thursdays 6-8pm", ""),
    ("I work 6-8pm on Tuesdays and 5-7pm on Thursdays", "[Tue 18:00-20:00 'work'] [Thu 17:00-19:00 'work']"),
    ("I'm free on Mondays except 2-4pm and 6-8pm", "[Mon 14:00-16:00 'Blocked time'] [Mon 18:00-20:00 'Blocked time']"),
    ("Mondays are free except 2-4pm and 6-8pm", "[Mon 14:00-16:00 'Blocked time'] [Mon 18:00-20:00 'Blocked time']"),
    ("I'm free on Mondays except work 2-4pm and choir 6-8pm", "[Mon 14:00-16:00 'work'] [Mon 18:00-20:00 'choir']"),
    ("Mondays are free except work 2-4pm", "[Mon 14:00-16:00 'work']"),
    ("No classes on Mondays except math 2-4pm and physics 5-6pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-17:00 'Blocked time'] [Mon 18:00-24:00 'Blocked time']"),
    ("I'm free Mondays 2-4pm, Wednesdays 6-8pm I work", "[Wed 18:00-20:00 'Blocked time']"),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm for choir", "[Wed 18:00-20:00 'Blocked time']"),
    ("I can take classes after work Tuesdays 6-8pm", ""),
    ("I can take classes around my job Tuesdays 6-8pm", ""),
    // Class subjects, later weekdays and refusals.
    ("No classes on Mondays except math 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except chemistry 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except calculus 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except online 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except ideally 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except I'm okay with 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except I'm fine with 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays unless they start between 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays unless it fits 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays unless required 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except early ones 8-10am", "[Mon 00:00-08:00 'Blocked time'] [Mon 10:00-24:00 'Blocked time']"),
    ("I'm open to classes Tuesdays 6-8pm and Thursdays 6-8pm", ""),
    ("Available for classes Tuesdays 6-8pm, Thursdays 6-8pm", ""),
    ("I'm available Tuesdays 6-8pm and Thursdays 6-8pm", ""),
    ("I won't be babysitting Tuesdays 6-8pm and Thursdays 6-8pm", ""),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm", ""),
    ("I don't have to be at the gym Tuesdays 6-8pm and Thursdays 5-7pm", ""),
    ("I work Tuesdays 6-8pm and Thursdays 6-8pm", "[Tue 18:00-20:00 'work'] [Thu 18:00-20:00 'work']"),
    ("I'm not supposed to be on campus Tuesdays 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("I'm not supposed to have classes Tuesdays 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("I can't really schedule anything Tuesdays 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("I don't want to be stuck on campus Tuesdays 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("I can't be in a seminar Tuesdays 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("I'm free on Mondays except 2-4pm", "[Mon 14:00-16:00 'Blocked time']"),
    ("Mondays are free except 2-4pm", "[Mon 14:00-16:00 'Blocked time']"),
    ("I have nothing on Mondays except work 2-4pm and choir 6-8pm", "[Mon 14:00-16:00 'work'] [Mon 18:00-20:00 'choir']"),
    ("I'm free Mondays except 2-4pm and 6-8pm", "[Mon 14:00-16:00 'Blocked time'] [Mon 18:00-20:00 'Blocked time']"),
    ("I can take classes Tuesdays 6-8pm", ""),
    ("I can do Tuesdays 6-8pm", ""),
    ("Happy to take classes Tuesdays 6-8pm", ""),
    // The student's own free time, offers and denied activities.
    ("I have nothing on Mondays except work 6-8pm", "[Mon 18:00-20:00 'work']"),
    ("I have no classes on Mondays except I work 6-8pm", "[Mon 18:00-20:00 'work']"),
    ("No classes on Mondays except work 6-8pm", "[Mon 18:00-20:00 'work']"),
    ("Nothing on Mondays except choir 6-8pm", "[Mon 18:00-20:00 'choir']"),
    ("I'm usually free Mondays except 2-4pm", "[Mon 14:00-16:00 'Blocked time']"),
    ("I'm always free Mondays except 2-4pm", "[Mon 14:00-16:00 'Blocked time']"),
    ("We're free Mondays except 2-4pm", "[Mon 14:00-16:00 'Blocked time']"),
    ("My schedule is free Mondays except 2-4pm", "[Mon 14:00-16:00 'Blocked time']"),
    ("I'm free Mondays except 2-4pm", "[Mon 14:00-16:00 'Blocked time']"),
    ("I'm open to classes Tuesdays 6-8pm", ""),
    ("I'm open to evening classes Tuesdays 6-8pm", ""),
    ("Available for classes Tuesdays 6-8pm", ""),
    ("Free after class Tuesdays 6-8pm", ""),
    ("I won't be babysitting Tuesdays 6-8pm", ""),
    ("I won't be at the gym Tuesdays 6-8pm", ""),
    ("I won't be at band rehearsal Tuesdays 6-8pm", ""),
    ("I don't have to be at the gym Tuesdays 6-8pm", ""),
    ("I don't need to be at the office Tuesdays 6-8pm", ""),
    ("On Tuesdays I won't be at the gym 6-8pm", ""),
    ("I don't have a book club Tuesdays 6-8pm", ""),
    ("On Mondays, start after 10, no classes after 5 all day", ""),
    ("I'm free Mondays 2-4pm", ""),
    ("I'm available Tuesdays 6-8pm", ""),
    // Reasons, exceptions, whole week limits and minimums.
    ("I'm not available Tuesdays 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("I won't be available Tuesdays 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("I can't be on campus Tuesdays 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("Please don't schedule anything Tuesdays 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("On Tuesdays I can't be on campus 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("On Tuesdays I'm not available 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("I don't like mornings because I work Tuesdays 6-8pm", "avoid=[EarlyMorning, Morning] [Tue 18:00-20:00 'work']"),
    ("I'm not a morning person so I have choir Tuesdays 6-8pm", "avoid=[EarlyMorning, Morning] [Tue 18:00-20:00 'choir']"),
    ("I can't miss choir Tuesdays 6-8pm", "[Tue 18:00-20:00 'choir']"),
    ("I can't start before 10 because I work Tuesdays 6-8pm", "start>=10:00 flexible=false [Tue 18:00-20:00 'work']"),
    ("After school job Tuesdays 6-8pm", "[Tue 18:00-20:00 'After school job']"),
    ("Open gym Tuesdays 6-8pm", "[Tue 18:00-20:00 'Open gym']"),
    ("No classes on Mondays except 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Fridays unless 10am-2pm", "[Fri 00:00-10:00 'Blocked time'] [Fri 14:00-24:00 'Blocked time']"),
    ("No classes on Monday outside 9am-5pm", "[Mon 00:00-09:00 'Blocked time'] [Mon 17:00-24:00 'Blocked time']"),
    ("No classes on Monday other than 6-8pm", "[Mon 00:00-18:00 'Blocked time'] [Mon 20:00-24:00 'Blocked time']"),
    ("No Mondays except between 10am and 2pm", "[Mon 00:00-10:00 'Blocked time'] [Mon 14:00-24:00 'Blocked time']"),
    ("No classes on Friday since I work 9-5", "off=[Friday] required=true"),
    ("On Mondays, no classes before 10, done by 5 every day", "end<=17:00 flexible=false"),
    ("No classes on Mondays before 10 and done by 5 every day", "end<=17:00 flexible=false"),
    ("On Mondays, start after 10, no classes after 6 any day", "end<=18:00 flexible=false"),
    ("On Fridays, done by 3, no classes before 9 the rest of the week", "start>=09:00 flexible=false"),
    ("3 classes a day, a minimum", ""),
    ("3 classes a day, an absolute minimum", ""),
    // Parts of a day and denied work.
    ("No classes before 10 on Monday mornings", ""),
    ("I can't start before 10 on Monday mornings", ""),
    ("Start after 10 on Monday mornings", ""),
    ("Done by 5 on Friday evenings", ""),
    ("No classes after 5 on Friday afternoons", ""),
    ("No classes before 10 on Monday, Tuesday mornings", ""),
    ("I want lunch, done by 5 on Friday evenings", "lunch=true"),
    ("On Tuesdays I can't work 6-8pm", ""),
    ("On Tuesdays I cannot work 6-8pm", ""),
    ("On Tuesdays I cant work 6-8pm", ""),
    ("I can't work 6-8pm on Tuesdays", ""),
    ("On Tuesdays I have no work 6-8pm", ""),
    ("On Tuesdays I don't work 6-8pm", ""),
    ("I can't work Tuesdays 6-8pm", ""),
    ("I have no lab Tuesdays 6-8pm", ""),
    ("On Tuesdays I can't take classes 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("On Tuesdays I can't do 6-8pm", "[Tue 18:00-20:00 'Blocked time']"),
    ("No classes on Monday morning before 10", ""),
    ("No classes on Monday before 10 and no classes after 5", ""),
    ("On Mondays, no classes before 10, no classes after 5", ""),
    ("On Mondays, I start after 10 and my classes should be done by 5", ""),
    ("No classes on Monday morning (8-10am)", "[Mon 08:00-10:00 'Blocked time']"),
    ("No classes on Monday morning at 8-10am", "[Mon 08:00-10:00 'Blocked time']"),
    ("No classes on Monday at 6-8pm", "[Mon 18:00-20:00 'Blocked time']"),
    ("3 classes a day, at an absolute minimum", ""),
    ("3 classes a day; at the very least", ""),
    ("3 classes a day \u{2013} at the very least", ""),
    // Limits under a weekday and work shifts.
    ("On Mondays, I don't want classes before 10", ""),
    ("On Mondays, I can't start before 10", ""),
    ("On Mondays, I need my classes done by 5", ""),
    ("On Mondays, my classes should be done by 5", ""),
    ("Mondays off and I need to be done by 5", "end<=17:00 flexible=false off=[Monday] required=false"),
    ("No classes on Monday between 6-8pm", "[Mon 18:00-20:00 'Blocked time']"),
    ("Work Tuesdays between 6pm-8pm, lunch", "lunch=true [Tue 18:00-20:00 'Work']"),
    ("No classes on Monday mornings", ""),
    ("Work Tuesdays 8-5, lunch", "lunch=true [Tue 08:00-17:00 'Work']"),
    ("Work Tuesdays 8-4, lunch", "lunch=true [Tue 08:00-16:00 'Work']"),
    ("Work Tuesdays 9-6, lunch", "lunch=true [Tue 09:00-18:00 'Work']"),
    ("Work Tuesdays 12-5, lunch", "lunch=true [Tue 12:00-17:00 'Work']"),
    ("Work Tuesdays 8-5pm, lunch", "lunch=true [Tue 08:00-17:00 'Work']"),
    ("Work Tuesdays noon-5, lunch", "lunch=true [Tue 12:00-17:00 'Work']"),
    ("Work Tuesdays 8-6, lunch", "lunch=true [Tue 08:00-18:00 'Work']"),
    ("Work Tuesdays 8-6pm, lunch", "lunch=true [Tue 08:00-18:00 'Work']"),
    ("work Tuesdays 1-5", "[Tue 13:00-17:00 'work']"),
    ("work Tuesdays 1\u{2013}5", "[Tue 13:00-17:00 'work']"),
    ("On Tuesdays I work 9am-5pm, lunch", "lunch=true [Tue 09:00-17:00 'work']"),
    ("Tuesdays I work 6pm-8pm, lunch", "lunch=true [Tue 18:00-20:00 'work']"),
    ("Fridays off, work 6-8pm", "off=[Friday] required=false"),
    ("3 classes a day, at the very least", ""),
    ("3 classes a day at the least", ""),
    ("I dont want nights", "avoid=[Night]"),
    ("I dont prefer nights", ""),
    ("I dont want a maximum of 2 classes a day", ""),
    // Meridiems and minimums.
    ("On Mondays, I need my classes to be done by 5", ""),
    ("No classes on Monday between 6pm and 8pm", "[Mon 18:00-20:00 'Blocked time']"),
    ("No classes on Monday from 6:xx to 8pm", ""),
    ("Work Tuesdays 6pm-8, lunch", "lunch=true [Tue 18:00-20:00 'Work']"),
    ("Work Tuesdays 9-5, lunch", "lunch=true [Tue 09:00-17:00 'Work']"),
    ("Work Tuesdays 6-8 p. m.", "[Tue 18:00-20:00 'Work']"),
    ("Done by 5 a. mx", ""),
    ("3 classes a day, at minimum", ""),
    ("4 hours daily (at minimum)", ""),
    ("I don't ever prefer nights", ""),
    ("I don't want a maximum of 2 classes a day", ""),
    ("I don't want more than 2 classes a day", "maxc=2"),
    // Shared weekdays and partial clocks.
    ("Mondays: I need to be done by 5", ""),
    ("No classes on Monday, Tuesday: no classes before 10", "off=[Monday] required=true"),
    ("No classes on Monday from 6pm to 8pm", "[Mon 18:00-20:00 'Blocked time']"),
    ("Work Tuesdays 9am-5, lunch", "lunch=true [Tue 09:00-17:00 'Work']"),
    ("Work Tuesdays 9am-5:30, lunch", "lunch=true [Tue 09:00-17:30 'Work']"),
    ("Done by 5 amx", ""),
    ("Work Tuesdays 6-8 pmx", ""),
    ("3 classes a day, minimum", ""),
    ("4 hours daily (minimum)", ""),
    ("I don't prefer nights", ""),
    ("I prefer nights", "prefer=[Night]"),
    // Separate requests and waitlists.
    ("Mondays: no classes before 10", ""),
    ("No classes before 10 on Mondays and Fridays off", "off=[Friday] required=false"),
    ("No classes on Monday, Tuesday 6-8pm", "off=[Monday] required=true [Tue 18:00-20:00 'Blocked time']"),
    ("Work Tuesdays 9-5:30pm", "[Tue 09:00-17:30 'Work']"),
    ("Work Tuesdays 9-5pm", "[Tue 09:00-17:00 'Work']"),
    ("Done by 5/30", ""),
    ("Work Tuesdays 6-8/30", ""),
    ("Never accept waitlists", "seats=OpenSeatsOnly"),
    ("Are waitlists allowed?", ""),
    ("3 classes a day minimum", ""),
    ("4 hours daily or more", ""),
    ("Mornings are when I work", ""),
    // First review.
    ("No classes on Mondays before 10", ""),
    ("Work Tuesdays, 6pm-8pm", "[Tue 18:00-20:00 'Work']"),
    ("Work Mondays 6-6pm", ""),
    ("Avoid mornings and evenings", "avoid=[EarlyMorning, Morning, Evening]"),
    ("I work nights", ""),
    ("Avoid wait lists", "seats=OpenSeatsOnly"),
    ("Waitlists are fine if no open seats", "seats=WaitlistOk"),
    ("More than 3 classes a day", ""),
    ("At most 2.5 hours a day", ""),
    ("Done by 5:3", "end<=17:03"),
    // Examples from the Swift app.
    ("No classes before 10, choir Tuesdays 6-8pm, Fridays off", "start>=10:00 flexible=false off=[Friday] required=false [Tue 18:00-20:00 'choir']"),
    ("no classes before 10", "start>=10:00 flexible=false"),
    ("done by 5", "end<=17:00"),
    ("I work Fridays so I need them off", "off=[Friday] required=true"),
    ("No classes on Mondays please", "off=[Monday] required=true"),
    ("Mondays off would be great", "off=[Monday] required=false"),
    ("Ideally nothing before 10 in the morning", "start>=10:00 flexible=true"),
    ("I can\u{2019}t do classes before 10", "start>=10:00 flexible=false"),
    ("I don\u{2019}t want more than three classes a day", "maxc=3"),
    ("I don\u{2019}t want too many classes", ""),
    ("No more than 5 hours of class each day", "maxh=5"),
    // Offered hours with words after the last weekday.
    ("I can take classes Mondays 2-4pm and Wednesdays 6-8pm if I have to", ""),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm outside of work", ""),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm if work allows", ""),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm once I finish work", ""),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm unless I have work", ""),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm for dance class", ""),
    ("I can take classes Tuesdays 6-8pm and Thursdays 6-8pm when I have a ride", ""),
    ("I can take classes Tuesdays 6-8pm and Thursdays 6-8pm instead of working", ""),
    ("I can take classes Tuesdays 6-8pm and Thursdays 6-8pm near my job", ""),
    ("I can take classes 6-8pm on Tuesdays and 5-7pm on Thursdays if I have to", ""),
    ("I can take classes Tuesdays 6-8pm if I have to", ""),
    // Course names that contain a commitment word.
    ("No classes on Mondays except sports analytics 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except sports marketing 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except sports psychology 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except family law 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except research design 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except research ethics 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except game programming 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except game art 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except dance history 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except sports medicine club 2-4pm", "[Mon 14:00-16:00 'sports medicine club']"),
    ("No classes on Mondays except robotics club 2-4pm", "[Mon 14:00-16:00 'robotics club']"),
    ("No classes on Mondays except tutoring math 2-4pm", "[Mon 14:00-16:00 'tutoring math']"),
    // Jobs introduced like an offer.
    ("I can take over a shift Tuesdays 6-8pm", "[Tue 18:00-20:00 'can take over shift']"),
    ("I can do after school tutoring Tuesdays 6-8pm", "[Tue 18:00-20:00 'do after school tutoring']"),
    ("I'm okay with after school work Tuesdays 6-8pm", "[Tue 18:00-20:00 'with after school work']"),
    ("I can make it through practice Tuesdays 6-8pm", "[Tue 18:00-20:00 'make it through practice']"),
    // Unfamiliar words after a readable exception.
    ("No classes on Mondays except 2-4pm, my commute is 5-6pm, lunch", "lunch=true [Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except 2-4pm and keep 12-1pm free for lunch", "lunch=true [Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except 2-4pm and dog walking 5-6pm, Fridays off", "off=[Friday] required=false [Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except math 2-4pm and pottery 5-6pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    // Close wordings of supported requests.
    ("Mondays are free, except 2-4pm", "[Mon 14:00-16:00 'Blocked time']"),
    ("I don't want classes on Mondays except 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("I can't take classes on Mondays except 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("Keep Mondays free except 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("I'm open to classes Tuesdays 6-8pm and also Thursdays 6-8pm", ""),
    // Requests for a free day that are denied.
    ("I don't want Mondays free except 2-4pm", ""),
    ("I don't want Mondays off except 2-4pm", ""),
    ("I don't need Mondays off except 2-4pm", ""),
    ("Please don't leave Mondays free except 2-4pm", ""),
    ("I don't have to keep Mondays free except 2-4pm", ""),
    ("I don't have to take classes on Mondays except 2-4pm", ""),
    // Jobs named after another commitment.
    ("I can do after work tutoring Tuesdays 6-8pm", "[Tue 18:00-20:00 'do after work tutoring']"),
    ("I can do after my shift tutoring Tuesdays 6-8pm", "[Tue 18:00-20:00 'do after shift tutoring']"),
    ("I can do after dinner work Tuesdays 6-8pm", "[Tue 18:00-20:00 'do after dinner work']"),
    ("I can do over the shift Tuesdays 6-8pm", "[Tue 18:00-20:00 'can do over shift']"),
    // Words after the last of several offered weekdays.
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm (work)", "[Wed 18:00-20:00 'Blocked time']"),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm (choir)", "[Wed 18:00-20:00 'Blocked time']"),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm I have to take a class", "[Wed 18:00-20:00 'Blocked time']"),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm I'm at home", ""),
    ("I'm free Mondays 2-4pm and Wednesdays 6-8pm work is canceled", ""),
    // A clear day, and more course names.
    ("Mondays are clear, except 2-4pm", "[Mon 14:00-16:00 'Blocked time']"),
    ("No classes on Mondays except church law 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except game animation 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except soccer theory 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except coaching theory 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except sports analytics 101 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except sports marketing ii 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except family law i 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except family business analytics 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except family business management 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    ("No classes on Mondays except sports analytics and family law 2-4pm", "[Mon 00:00-14:00 'Blocked time'] [Mon 16:00-24:00 'Blocked time']"),
    // Either a course or an event.
    ("No classes on Mondays except church music 2-4pm", ""),
    ("No classes on Mondays except dance performance 2-4pm", ""),
    // Other phrases checked in the same review.
    ("No classes before 10, I have robotics club Tuesdays and Thursdays 6\u{2013}8pm, I'd like Fridays off and a lunch break", "start>=10:00 flexible=false off=[Friday] required=false lunch=true [Tue/Thu 18:00-20:00 'robotics club']"),
    ("On Mondays, done by 5, lunch, no classes before 9", "start>=09:00 flexible=false lunch=true"),
    ("No classes on Monday, done by 5", "end<=17:00 flexible=false off=[Monday] required=true"),
    ("I work 9am-5pm on Tuesdays", "[Tue 09:00-17:00 'work']"),
    ("On Tuesdays I work 9am-5pm", "[Tue 09:00-17:00 'work']"),
    ("Tuesdays I work 6pm-8pm", "[Tue 18:00-20:00 'work']"),
    ("Keep Mondays free except pottery 2-4pm", ""),
    ("I don't want classes on Mondays except pottery 2-4pm", ""),
    ("Mondays off except 2-4pm", "off=[Monday] required=false"),
    ("I can take classes after I finish my shift Tuesdays 6-8pm", ""),
    ("I can do evenings after I finish work Tuesdays 6-8pm", ""),
];

fn describe(draft: &PreferencesDraft) -> String {
    let mut parts = Vec::new();
    if let Some(times) = &draft.preferred_times {
        parts.push(format!("prefer={times:?}"));
    }
    if let Some(times) = &draft.avoided_times {
        parts.push(format!("avoid={times:?}"));
    }
    if let Some(start) = &draft.earliest_start {
        parts.push(format!("start>={start}"));
    }
    if let Some(end) = &draft.latest_end {
        parts.push(format!("end<={end}"));
    }
    // Firmness matters only when a limit was read.
    if draft.earliest_start.is_some() || draft.latest_end.is_some() {
        if let Some(flexible) = draft.time_limits_flexible {
            parts.push(format!("flexible={flexible}"));
        }
    }
    if let Some(days) = &draft.days_off {
        let required = draft.days_off_required.unwrap_or_default();
        parts.push(format!("off={days:?} required={required}"));
    }
    if let Some(layout) = draft.layout {
        parts.push(format!("layout={layout:?}"));
    }
    if let Some(count) = draft.max_classes_per_day {
        parts.push(format!("maxc={count}"));
    }
    if let Some(hours) = draft.max_hours_per_day {
        parts.push(format!("maxh={hours}"));
    }
    if let Some(breaks) = draft.breaks {
        parts.push(format!("breaks={breaks:?}"));
    }
    if let Some(lunch) = draft.wants_lunch {
        parts.push(format!("lunch={lunch}"));
    }
    if let Some(format) = draft.format {
        parts.push(format!("format={format:?}"));
    }
    if let Some(seats) = draft.seats {
        parts.push(format!("seats={seats:?}"));
    }
    for block in draft.blocked_times.iter().flatten() {
        let days: Vec<_> = block
            .days
            .iter()
            .map(|day| format!("{day:?}")[..3].to_string())
            .collect();
        parts.push(format!(
            "[{} {}-{} '{}']",
            days.join("/"),
            block.start,
            block.end,
            block.label
        ));
    }
    parts.join(" ")
}

#[test]
fn every_reported_phrase_gives_its_expected_result() {
    let base = existing_survey();
    let mut wrong = Vec::new();
    for (text, expected) in REPORTED {
        let draft = interpret(text).unwrap_or_default();
        let found = describe(&draft);
        let changed = expected.is_empty() && draft.applied(&base) != base;
        if found != *expected || changed {
            wrong.push(format!("{text}\n  expected {expected}\n  found    {found}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} phrases are wrong:\n{}",
        wrong.len(),
        REPORTED.len(),
        wrong.join("\n")
    );
}
